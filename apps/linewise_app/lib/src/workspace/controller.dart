import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';

import 'outbox.dart';
import 'native_commands.dart';
import 'playback_events.dart';
import 'settings_store.dart';
import 'queue_transport.dart';
import 'session_lifetime.dart';
import 'media_configuration_failure.dart';
import 'service_availability.dart';
import 'client_runtime_log.dart';
import 'alignment_audition.dart';

export 'service_models.dart';
export 'speech_settings.dart';

/// One transport façade for every page. It forwards Rust projections and never
/// computes grouping, cleaning, scoring, scheduling, audio tracks or progress.
abstract interface class WorkspaceApi {
  Future<void> open(String databasePath);
  Future<dynamic> query(Map<String, dynamic> command);
  Future<dynamic> write(PendingWrite request);
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  );
}

/// Optional transport capability. Each batch contains the original shared-log
/// events; an empty batch is a connection check, never simulated progress.
abstract interface class WorkspaceEventSource {
  Stream<List<Map<String, dynamic>>> subscribeEvents(int afterSequence);
}

class WorkspaceCancelled implements Exception {
  const WorkspaceCancelled();
}

abstract interface class PlaybackDevice {
  Future<void> apply(Map<String, dynamic> view);
  Widget buildVideo();
  Future<void> dispose();
}

class WorkspaceController extends ChangeNotifier {
  WorkspaceController({
    required this.api,
    required this.root,
    required this.outbox,
    this.onPlayback,
    this.device,
    this.createAuditionDevice,
    this.loadSecrets,
    this.saveSecrets,
    this.cancelCurrent,
    this.queueProcessing = false,
    this.runtimeLog = const NoopClientRuntimeLog(),
    this.technicalDetails = true,
  });
  final WorkspaceApi api;
  final Directory root;
  final RequestOutbox outbox;
  final Future<void> Function(Map<String, dynamic>)? onPlayback;
  final PlaybackDevice? device;
  final AlignmentAuditionDeviceFactory? createAuditionDevice;
  AlignmentAudition? _alignmentAudition;
  int _auditionEpoch = 0;
  AlignmentAudition? get alignmentAudition => _alignmentAudition;
  final Future<Map<String, String>> Function()? loadSecrets;
  final Future<void> Function(Map<String, String>)? saveSecrets;
  final Future<void> Function()? cancelCurrent;
  final bool queueProcessing;
  final ClientRuntimeLog runtimeLog;
  final bool technicalDetails;
  bool ready = false;
  bool busy = false;
  bool _disposed = false;
  bool _started = false;
  final _calls = SessionDispatchGate();
  Future<void>? _startFuture;
  Future<void>? _closeFuture;
  Future<void>? _deviceDisposal;
  bool get closing => _calls.sealed;
  String? notice;
  List<Map<String, dynamic>> library = [];
  List<Map<String, dynamic>> reviews = [];
  List<PendingWrite> pending = [];
  // A native, explicitly mapped rejection observed in this session. It is not
  // inferred from preferences and is not persisted as an unknown-result fact.
  final Map<String, String> pendingAdmissionNotices = {};
  final Set<String> _resolvedAdmissionNotices = {};
  List<PendingWrite> get visiblePending => pending
      .where((request) => !_resolvedAdmissionNotices.contains(request.id))
      .toList();
  String? currentTextServiceIdentity;
  int? currentCueGroupingVersion;
  List<CompletedWrite> completedWrites = [];
  List<Map<String, dynamic>> processingJobs = [];
  int queueDepth = 0;
  String? queueNotice;
  String? runtimeFailureNotice;
  Map<String, dynamic>? queueBlocker;
  String? lastSubmittedJobId;
  final Set<String> queueActionsInFlight = {};
  int _queueEpoch = 0;
  int _queueReadsInFlight = 0;
  String? _queueProjection;
  String? _loggedRuntimeFailureCode;
  bool _progressReadFailed = false;
  Map<String, dynamic>? course;
  Map<String, dynamic>? playback;
  Map<String, dynamic>? score;
  Map<String, dynamic> serviceConfig = {
    'profiles': <dynamic>[],
    'routes': <String, dynamic>{},
  };
  Map<String, dynamic> preferences = {};
  Map<String, dynamic> runtimePaths = {};
  String? runtimePathsNotice;
  bool _runtimePathsLoaded = false;
  Map<String, dynamic> localModelPreparation = {};
  bool get localModelsPreparing => localModelPreparation['running'] == true;
  Map<String, dynamic> get installedModelDefaults =>
      Map<String, dynamic>.from(runtimePaths['model_defaults'] as Map? ?? {});
  bool serviceSettingsLoaded = false;
  bool learningSettingsLoaded = false;
  String? serviceSettingsReadError;
  String? learningSettingsReadError;
  bool get serviceSettingsLoading => _serviceConfigurationLoading;
  bool serviceAvailabilityChecking = false;
  List<Map<String, dynamic>> serviceAvailabilityResults = [];
  String? serviceAvailabilityNotice;
  int _serviceAvailabilityEpoch = 0;
  double desiredRetention = 0.9;
  Map<String, dynamic> studyLimits = {
    'new_per_day': null,
    'review_per_day': null,
  };
  Map<String, dynamic> reviewSummary = {};
  final List<Map<String, dynamic>> events = [];
  int _sequence = 0;
  Timer? _eventPoll;
  StreamSubscription<List<Map<String, dynamic>>>? _eventStream;
  Timer? _eventReconnect;
  int _eventStreamEpoch = 0;
  bool _eventStreamConnected = false;
  bool _polling = false;
  Future<void> _progressWrites = Future.value();
  final Map<String, Map<String, dynamic>> _unsavedProgress = {};
  bool _serviceConfigurationUncertain = false;
  bool _serviceConfigurationLoading = false;
  static const _configurationLoadingNotice = '服务设置正在恢复，处理进度和停止操作仍可使用。';
  int _playbackEpoch = 0;
  int _libraryEpoch = 0;
  int _libraryReadEpoch = 0;
  final Map<String, String> _publishedLibraryTokens = {};
  final Map<String, String> _publishedCourseTokens = {};
  final Map<String, String> _publishedMediaTokens = {};
  String? _mediaSyncMaterialId;
  bool _publicationRefreshInFlight = false;
  int _publicationRetryAfterMs = 0;
  String? _publicationReadNotice;
  static const _publicationRefreshFailure = '新保存的课程内容暂时无法刷新；已有课程可继续使用，请稍后刷新进度。';

  List<Map<String, dynamic>> get sentences =>
      (course?['sentences'] as List? ?? []).cast<Map<String, dynamic>>();
  String? get materialId => course?['material_id'] as String?;
  String get localWhisperModelPath =>
      _localModelPath('local_whisper_model_path', 'android_whisper_model_path');
  String get localAlignmentModelPath => _localModelPath(
    'local_alignment_model_path',
    'android_alignment_model_path',
  );
  String get localAcousticModelPath => _localModelPath(
    'local_acoustic_model_path',
    'android_acoustic_model_path',
  );

  /// Native import DTO only. Shared Rust owns alignment policy and execution.
  Map<String, dynamic> get nativeAudioConfiguration => {
    'model_path': localWhisperModelPath,
    'job_root': '${root.path}/speech',
    if (localAlignmentModelPath.isNotEmpty)
      'offline_alignment': {
        'model_path': localAlignmentModelPath,
        'job_root': '${root.path}/offline-alignment',
        if (localAcousticModelPath.isNotEmpty)
          'acoustic': {'model_path': localAcousticModelPath},
      },
  };

  /// Explicit UI consent only. Shared Rust validates language, assets and GPU.
  bool get windowsGpuWhisperSelected {
    if (!Platform.isWindows || preferences['windows_gpu_offline_v1'] != true) {
      return false;
    }
    final speech = serviceConfig['speech'];
    final routes = speech is Map ? speech['routes'] : null;
    final route = routes is Map ? routes['file_asr'] : null;
    return route is Map && route['kind'] == 'local_whisper';
  }

  /// UI command selection only; shared Rust resolves the processing policy.
  bool get windowsLocalTextServicesSelected =>
      windowsGpuWhisperSelected &&
      preferences['windows_local_text_services_v1'] == true;

  bool get windowsGpuOfflineSelected =>
      windowsGpuWhisperSelected && !windowsLocalTextServicesSelected;

  String _localModelPath(String key, String oldAndroidKey) {
    final selected = preferences[key] as String? ?? '';
    if (selected.isNotEmpty) return selected;
    final cleared = preferences['local_model_explicit_clear_v1'];
    if (cleared is Map && cleared[key] == true) return '';
    if (Platform.isAndroid) {
      final old = preferences[oldAndroidKey] as String? ?? '';
      if (old.isNotEmpty) return old;
    }
    // Historical blank values had no explicit-clear identity. This one-time
    // migration adopts prepared defaults; later GUI clears carry the marker.
    return installedModelDefaults[key] as String? ?? '';
  }

  bool get readingOnly => course?['reading_only'] == true;
  Map<String, dynamic>? get currentSentence {
    final id = playback?['sentence_id'];
    for (final sentence in sentences) {
      if (sentence['sentence_id'] == id) return sentence;
    }
    return sentences.firstOrNull;
  }

  /// Log recording is a best-effort client side effect, never a business gate.
  void _record(
    ClientLogEvent event, {
    String? code,
    String? requestId,
    int? httpStatus,
    String? vendorRequestId,
    String? vendorCode,
    int? wsCloseCode,
    String? wsMessageType,
    String? pausePhase,
    int? pauseElapsedMs,
    String? pauseFailureKind,
  }) {
    try {
      runtimeLog.record(
        event,
        code: code,
        requestId: requestId,
        httpStatus: httpStatus,
        vendorRequestId: vendorRequestId,
        vendorCode: vendorCode,
        wsCloseCode: wsCloseCode,
        wsMessageType: wsMessageType,
        pausePhase: pausePhase,
        pauseElapsedMs: pauseElapsedMs,
        pauseFailureKind: pauseFailureKind,
      );
    } catch (_) {
      // A substituted diagnostic sink must not change a command's outcome.
    }
  }

  static const _runtimeFailureCodes = {
    'processing.queue_read_failed',
    'processing.queue_claim_failed',
    'processing.queue_identity_unavailable',
    'processing.app_identity_unavailable',
    'processing.database_mismatch',
    'processing.cancel_settlement_failed',
    'processing.cancel_monitor_failed',
    'processing.queue_result_unavailable',
    'processing.queue_job_missing',
    'processing.queue_ownership_changed',
    'processing.queue_settlement_unavailable',
    'processing.queue_settlement_conflict',
    'processing.queue_settlement_failed',
    'processing.worker_exited',
  };

  Future<void> start() {
    if (_disposed || closing) return Future.value();
    return _startFuture ??= _calls.run(_start);
  }

  Future<void> _start() async {
    if (_started || _disposed || closing) return;
    _started = true;
    try {
      await root.create(recursive: true);
      await _calls.run(() => api.open('${root.path}/linewise.sqlite'));
      if (_disposed || closing) return;
      ready = true;
      unawaited(_retryDeletedTaskDiagnostics());
      _serviceConfigurationLoading = true;
      _serviceConfigurationUncertain = true;
      notice = _configurationLoadingNotice;
      if (queueProcessing) {
        // A surviving worker may hold App while this engine republishes its
        // settings. Queue reads/cancel use independent ports and stay usable.
        await refreshProcessing();
        _startEventPolling();
      }
      _notify();
      await _restoreServiceSettings();
      if (_disposed || closing) return;
      if (queueProcessing) {
        unawaited(_refreshLocalInitially());
      } else {
        await refresh();
        _startEventPolling();
      }
      _record(ClientLogEvent.sessionStarted);
    } catch (_) {
      _record(ClientLogEvent.sessionStartFailed);
      notice = '本地资料暂时无法打开，请重新启动应用。';
    }
    _notify();
  }

  Future<void> _retryDeletedTaskDiagnostics() async {
    final log = runtimeLog;
    if (log is! ClientRuntimeLogTaskCleanup) return;
    final cleanupLog = log as ClientRuntimeLogTaskCleanup;
    List<String> requestIds;
    try {
      requestIds = await outbox.deletedTaskIds();
    } catch (_) {
      return;
    }
    for (final requestId in requestIds) {
      if (_disposed || closing) return;
      try {
        await cleanupLog.forgetTask(requestId);
      } catch (_) {
        // The existing outbox fence survives for the next startup. Diagnostic
        // IO must neither delay startup nor change any business outcome.
      }
    }
  }

  Future<void> reloadServiceSettings() {
    if (_disposed || closing || busy || _serviceConfigurationLoading) {
      return Future.value();
    }
    return _calls.run(_restoreServiceSettings);
  }

  Future<void> _restoreServiceSettings() async {
    _serviceConfigurationLoading = true;
    _serviceConfigurationUncertain = true;
    serviceSettingsReadError = null;
    var fileRead = false;
    _notify();
    try {
      final settings = File('${root.path}/settings.json');
      final exists = await settings.exists();
      final value = exists
          ? jsonDecode(await settings.readAsString()) as Map<String, dynamic>
          : <String, dynamic>{
              'services': {
                'profiles': <dynamic>[],
                'routes': <String, dynamic>{},
              },
              'preferences': <String, dynamic>{},
            };
      final services = Map<String, dynamic>.from(value['services'] as Map);
      if (value.containsKey('speech')) services['speech'] = value['speech'];
      final prefs = Map<String, dynamic>.from(
        value['preferences'] as Map? ?? {},
      );
      serviceConfig = services;
      preferences = prefs;
      serviceSettingsLoaded = true;
      fileRead = true;
      // Actual disk values can be displayed while configure waits for App.
      _notify();
      await _loadRuntimePaths();
      await _configure(services, exists ? await loadSecrets?.call() ?? {} : {});
      _serviceConfigurationUncertain = false;
      if (notice == _configurationLoadingNotice ||
          notice == '服务设置暂时无法加载，本地资料仍可浏览。请到设置检查。') {
        notice = null;
      }
    } catch (_) {
      if (!fileRead) serviceSettingsReadError = '服务设置文件暂时无法读取，请重试。';
      _serviceConfigurationUncertain = true;
      notice = '服务设置暂时无法加载，本地资料仍可浏览。请到设置检查。';
    } finally {
      _serviceConfigurationLoading = false;
      _notify();
    }
  }

  Future<void> _loadRuntimePaths() async {
    if (!Platform.isWindows || _runtimePathsLoaded) return;
    _runtimePathsLoaded = true;
    try {
      runtimePaths = Map<String, dynamic>.from(
        await _query({
          'runtime_paths': {
            'ffmpeg_path': preferences['ffmpeg_path'],
            'ffprobe_path': preferences['ffprobe_path'],
          },
        }) as Map,
      );
      runtimePathsNotice = null;
    } catch (_) {
      runtimePaths = {};
      runtimePathsNotice = '本地运行组件状态暂时无法读取，请重新启动应用；云服务设置仍可使用。';
    }
    _notify();
  }

  /// Explicit user action. The Rust service owns scanning/download/validation;
  /// polling only reads its progress and never changes service routing.
  Future<void> prepareLocalModels({required bool download}) async {
    if (!Platform.isWindows || localModelsPreparing || closing) return;
    localModelPreparation = Map<String, dynamic>.from(
      await _query({
        'prepare_local_models': {
          'model_root': runtimePaths['model_root'] ?? '${root.path}/models',
          'search_directories': ['${root.path}/models'],
          'selected': {
            'local_whisper_model_path': localWhisperModelPath,
            'local_alignment_model_path': localAlignmentModelPath,
            'local_acoustic_model_path': localAcousticModelPath,
          },
          'download': download,
        },
      }) as Map,
    );
    _notify();
    while (localModelsPreparing && !_disposed && !closing) {
      await Future<void>.delayed(const Duration(milliseconds: 250));
      if (_disposed || closing) return;
      localModelPreparation = Map<String, dynamic>.from(
        await _query({'local_model_preparation_status': {}}) as Map,
      );
      _notify();
    }
    if (_disposed || closing) return;
    runtimePaths['model_defaults'] = localModelPreparation['defaults'] ?? {};
    _notify();
  }

  Future<void> cancelLocalModelPreparation() async {
    if (!localModelsPreparing || closing) return;
    localModelPreparation = Map<String, dynamic>.from(
      await _query({'cancel_local_model_preparation': {}}) as Map,
    );
    _notify();
  }

  void _startEventPolling() {
    if (_disposed || closing) return;
    if (api is WorkspaceEventSource && _eventStream == null) {
      _connectEventStream();
    }
    _eventPoll ??= Timer.periodic(const Duration(milliseconds: 250), (_) {
      if (_eventStreamConnected) {
        // Queue cancellation/exit is a durable per-job projection. The
        // session-wide stage log cannot replace that separate observation.
        if (queueProcessing) unawaited(_observeProcessing());
      } else {
        unawaited(pollEvents());
      }
    });
  }

  void _connectEventStream() {
    if (_disposed || closing || api is! WorkspaceEventSource) return;
    final epoch = ++_eventStreamEpoch;
    _eventStreamConnected = false;
    try {
      _eventStream = (api as WorkspaceEventSource)
          .subscribeEvents(_sequence)
          .listen(
            (batch) {
              if (_disposed || closing || epoch != _eventStreamEpoch) return;
              _eventStreamConnected = true;
              _foldEvents(batch);
              if (queueProcessing && batch.isNotEmpty) {
                unawaited(_observeProcessing());
              }
            },
            onError: (Object _) => _eventStreamDisconnected(epoch),
            onDone: () => _eventStreamDisconnected(epoch),
            cancelOnError: true,
          );
    } catch (_) {
      _eventStreamDisconnected(epoch);
    }
  }

  void _eventStreamDisconnected(int epoch) {
    if (_disposed || closing || epoch != _eventStreamEpoch) return;
    _eventStreamConnected = false;
    _eventReconnect ??= Timer(const Duration(seconds: 1), () {
      _eventReconnect = null;
      if (_disposed || closing || epoch != _eventStreamEpoch) return;
      unawaited(_eventStream?.cancel());
      _eventStream = null;
      _connectEventStream();
    });
  }

  void _foldEvents(Iterable<Map<String, dynamic>> values) {
    var changed = false;
    for (final value in values) {
      final seq = value['seq'] as int;
      if (seq <= _sequence) continue;
      _sequence = seq;
      events.add(value);
      changed = true;
    }
    if (events.length > 300) events.removeRange(0, events.length - 300);
    if (changed) _notify();
  }

  Future<void> _refreshLocalInitially() async {
    try {
      await refresh();
    } catch (_) {
      if (!_disposed) {
        notice ??= '本地资料列表暂时无法刷新，处理进度仍可查看。';
        _notify();
      }
    }
  }

  Future<void> _observeProcessing() async {
    if (_queueReadsInFlight != 0) return;
    await refreshProcessing();
  }

  Future<void> refreshProcessing() {
    if (!queueProcessing || _disposed || closing) return Future.value();
    return _calls.run(_refreshProcessing);
  }

  Future<void> _refreshProcessing() async {
    _queueReadsInFlight++;
    final epoch = ++_queueEpoch;
    try {
      final value =
          await _query({'queue_snapshot': <String, dynamic>{}}) as Map;
      if (_disposed || epoch != _queueEpoch) return;
      final projection = jsonEncode(value);
      currentTextServiceIdentity =
          value['current_text_service_identity'] as String?;
      currentCueGroupingVersion = value['current_cue_grouping_version'] as int?;
      final runtimeNotice = value['runtime_notice'] as String?;
      final failure = value['runtime_failure'] as Map?;
      final failureCode = failure == null
          ? null
          : _runtimeFailureCodes.contains(failure['code'])
          ? failure['code'] as String
          : 'client.runtime_failure';
      if (failureCode != null && failureCode != _loggedRuntimeFailureCode) {
        _record(ClientLogEvent.runtimeFailure, code: failureCode);
      }
      _loggedRuntimeFailureCode = failureCode;
      _progressReadFailed = false;
      final failureNotice = failure == null
          ? null
          : technicalDetails
          ? '${failure['message'] as String}\n诊断码：${failure['code'] as String}'
          : failure['message'] as String;
      final notices = [?runtimeNotice, ?failureNotice, ?_publicationReadNotice];
      final projectedNotice = notices.isEmpty ? null : notices.join('\n');
      final jobs = (value['jobs'] as List).cast<Map<String, dynamic>>();
      final depth = (value['queue_depth'] as num).toInt();
      final blocker = (value['blocked_by'] as Map?)?.cast<String, dynamic>();
      if (projection == _queueProjection && queueNotice == projectedNotice) {
        await _refreshPublishedCourses();
        return;
      }
      _queueProjection = projection;
      final previousFailures = {
        for (final job in processingJobs) job['request_id']: job['failure'],
      };
      for (final job in jobs) {
        final failure = job['failure'];
        if (failure is! Map) continue;
        final previous = previousFailures[job['request_id']];
        final details = failure['details'] as Map?;
        final previousDetails = previous is Map
            ? previous['details'] as Map?
            : null;
        if (previous is Map &&
            previous['code'] == failure['code'] &&
            previous['kind'] == failure['kind'] &&
            const [
              'http_status',
              'request_id',
              'vendor_code',
              'ws_close_code',
              'ws_message_type',
            ].every((field) => previousDetails?[field] == details?[field])) {
          continue;
        }
        _record(
          ClientLogEvent.taskFailed,
          code: failure['code'] as String?,
          requestId: job['request_id'] as String?,
          httpStatus: details?['http_status'] is int
              ? details!['http_status'] as int
              : null,
          vendorRequestId: details?['request_id'] as String?,
          vendorCode: details?['vendor_code'] as String?,
          wsCloseCode: details?['ws_close_code'] as int?,
          wsMessageType: details?['ws_message_type'] as String?,
        );
      }
      processingJobs = jobs;
      queueDepth = depth;
      runtimeFailureNotice = failureNotice;
      queueNotice = projectedNotice;
      queueBlocker = blocker;
      _notify();
      await _refreshPublishedCourses();
    } catch (_) {
      if (_disposed || epoch != _queueEpoch) return;
      if (!_progressReadFailed) _record(ClientLogEvent.progressReadFailed);
      _progressReadFailed = true;
      queueNotice = [
        '处理进度暂时无法读取，原任务保留。请刷新查看。',
        ?runtimeFailureNotice,
      ].join('\n');
    } finally {
      _queueReadsInFlight--;
    }
    _notify();
  }

  /// Publication observations are supplied by Rust after atomic append. This
  /// only invalidates read projections; it never starts work or drives media.
  Map<String, String> _publicationTokens({bool includePreparation = true}) {
    final values = <String, Map<String, Map<String, dynamic>>>{};
    for (final job in processingJobs) {
      final material = job['material_id'];
      final request = job['request_id'];
      final rows = job['stage_progress'];
      if (material is! String ||
          material.isEmpty ||
          request is! String ||
          rows is! List) {
        continue;
      }
      final published = rows
          .whereType<Map>()
          .where(
            (row) =>
                row['stage'] == 'publish' &&
                row['unit'] == 'batches' &&
                row['measurement_issue'] == null,
          )
          .firstOrNull;
      final completed = published?['completed'];
      if (completed is! int || completed <= 0) continue;
      final token = <String, dynamic>{'publish': completed};
      if (includePreparation) {
        // These are engine measurements after a saved prefix exists, not a
        // client prediction that processing succeeded. Stable failures refresh
        // once; unrelated revisions/percentages do not cause repeated reads.
        for (final stage in ['cleanup', 'verification', 'translation']) {
          final measured = rows
              .whereType<Map>()
              .where(
                (row) =>
                    row['stage'] == stage && row['measurement_issue'] == null,
              )
              .firstOrNull;
          if (measured != null) {
            token[stage] = [
              measured['completed'],
              measured['total'],
              measured['status'],
              measured['unit'],
              measured['basis'],
            ];
          }
        }
      }
      (values[material] ??= {})[request] = token;
    }
    return {
      for (final entry in values.entries)
        entry.key: jsonEncode([
          for (final id in entry.value.keys.toList()..sort())
            [id, entry.value[id]],
        ]),
    };
  }

  /// A saved media completion authorizes one version synchronization. Poll
  /// times and ordinary clock replies are deliberately not version signals.
  Map<String, String> _mediaPublicationTokens() {
    final values = <String, Map<String, dynamic>>{};
    for (final job in processingJobs) {
      final request = job['request_id'];
      final result = job['result'];
      final material =
          job['material_id'] ?? (result is Map ? result['material_id'] : null);
      if (request is! String || material is! String || material.isEmpty) {
        continue;
      }
      final rows = job['stage_progress'] is List
          ? (job['stage_progress'] as List).whereType<Map>()
          : <Map>[];
      final published = rows.any(
        (row) =>
            row['stage'] == 'publish' &&
            row['unit'] == 'batches' &&
            row['measurement_issue'] == null &&
            row['completed'] is int &&
            (row['completed'] as int) > 0,
      );
      final media = rows
          .where(
            (row) =>
                row['stage'] == 'media' && row['measurement_issue'] == null,
          )
          .firstOrNull;
      if (job['state'] != 'completed' &&
          !(published && media?['status'] == 'completed')) {
        continue;
      }
      (values[material] ??= {})[request] = {
        'state': job['state'],
        if (media != null)
          'media': [
            media['completed'],
            media['total'],
            media['status'],
            media['unit'],
            media['basis'],
            if (media.containsKey('updated_at_ms')) media['updated_at_ms'],
            if (media.containsKey('observed_at_ms')) media['observed_at_ms'],
          ],
      };
    }
    return {
      for (final entry in values.entries)
        entry.key: jsonEncode([
          for (final id in entry.value.keys.toList()..sort())
            [id, entry.value[id]],
        ]),
    };
  }

  Future<void> _refreshPublishedCourses() async {
    if (_publicationRefreshInFlight ||
        _disposed ||
        closing ||
        busy ||
        DateTime.now().millisecondsSinceEpoch < _publicationRetryAfterMs) {
      return;
    }
    final observed = _publicationTokens();
    final mediaObserved = _mediaPublicationTokens();
    // Sentence preparation changes course details, never the library's saved
    // sentence count. Keep full-list reads limited to published batch changes.
    final published = _publicationTokens(includePreparation: false);
    final libraryChanged = {
      for (final entry in published.entries)
        if (_publishedLibraryTokens[entry.key] != entry.value)
          entry.key: entry.value,
    };
    final selected = course;
    final selectedId = materialId;
    final selectedToken = observed[selectedId];
    final mediaToken = mediaObserved[selectedId];
    final readMedia =
        selectedId != null &&
        mediaToken != null &&
        _publishedMediaTokens[selectedId] != mediaToken;
    final readCourse =
        readMedia ||
        (selectedId != null &&
            selectedToken != null &&
            _publishedCourseTokens[selectedId] != selectedToken);
    if (libraryChanged.isEmpty && !readCourse) return;
    _publicationRefreshInFlight = true;
    final epoch = _libraryEpoch;
    final libraryRead = libraryChanged.isEmpty ? null : ++_libraryReadEpoch;
    // Fence old native observations before any asynchronous version read. User
    // controls retain their normal priority and supersede this synchronization.
    final mediaEpoch = readMedia ? ++_playbackEpoch : null;
    if (readMedia) _mediaSyncMaterialId = selectedId;
    try {
      final nextLibrary = libraryRead == null
          ? null
          : (await _query({'library': <String, dynamic>{}}) as List)
                .cast<Map<String, dynamic>>();
      if (_disposed || closing || epoch != _libraryEpoch || busy) return;
      final nextCourse = !readCourse || !identical(course, selected)
          ? null
          : Map<String, dynamic>.from(
              await _query({
                'course': {'material_id': selectedId},
              }) as Map,
            );
      if (_disposed || closing || epoch != _libraryEpoch || busy) return;
      final nextPlayback =
          readMedia &&
              nextCourse != null &&
              nextCourse['reading_only'] != true &&
              identical(course, selected) &&
              mediaEpoch == _playbackEpoch
          ? Map<String, dynamic>.from(
              await _query({
                'playback': {
                  'material_id': selectedId,
                  'intent': {'snapshot': <String, dynamic>{}},
                },
              }) as Map,
            )
          : null;
      if (_disposed || closing || epoch != _libraryEpoch || busy) return;
      final latest = _publicationTokens();
      final latestPublished = _publicationTokens(includePreparation: false);
      final latestMedia = _mediaPublicationTokens();
      if (nextLibrary != null &&
          libraryRead == _libraryReadEpoch &&
          libraryChanged.entries.every(
            (entry) => latestPublished[entry.key] == entry.value,
          )) {
        library = nextLibrary;
        _publishedLibraryTokens.addAll(libraryChanged);
      }
      if (nextCourse != null &&
          identical(course, selected) &&
          materialId == selectedId &&
          nextCourse['material_id'] == selectedId &&
          latest[selectedId] == selectedToken &&
          (!readMedia ||
              (mediaEpoch == _playbackEpoch &&
                  latestMedia[selectedId] == mediaToken))) {
        if (readMedia &&
            nextCourse['reading_only'] != true &&
            nextPlayback?['material_id'] != selectedId) {
          throw const FormatException(
            'Media snapshot does not match saved course',
          );
        }
        // Adopt one course/media version before device IO. A stable sentence ID
        // preserves score and the mounted input. Translation-only refreshes
        // still never send Snapshot, Seek, Open or Apply commands.
        course = nextCourse;
        if (nextPlayback != null) await _applyPlayback(nextPlayback);
        if (selectedToken != null) {
          _publishedCourseTokens[selectedId!] = selectedToken;
        }
        if (readMedia &&
            mediaEpoch == _playbackEpoch &&
            identical(course, nextCourse)) {
          _publishedMediaTokens[selectedId] = mediaToken;
        }
      }
      _publicationRetryAfterMs = 0;
      _publicationReadNotice = null;
      final retainedNotice = queueNotice
          ?.split('\n')
          .where((line) => line != _publicationRefreshFailure)
          .join('\n');
      queueNotice = retainedNotice == null || retainedNotice.isEmpty
          ? null
          : retainedNotice;
      _notify();
    } catch (_) {
      _publicationRetryAfterMs = DateTime.now().millisecondsSinceEpoch + 1000;
      _publicationReadNotice = _publicationRefreshFailure;
      queueNotice = [
        if (queueNotice != null &&
            !queueNotice!.contains(_publicationRefreshFailure))
          queueNotice!,
        _publicationRefreshFailure,
      ].join('\n');
      _notify();
    } finally {
      if (readMedia) _mediaSyncMaterialId = null;
      _publicationRefreshInFlight = false;
    }
  }

  Future<void> _accepted(Map receipt) async {
    lastSubmittedJobId = receipt['request_id'] as String;
    _record(ClientLogEvent.commandAccepted, requestId: lastSubmittedJobId);
    await _resolveAdmissionDiagnostics();
    notice = '命令已保存在本机队列，完成后可在进度页打开结果。';
    try {
      pending = await outbox.pending();
    } catch (_) {
      queueNotice = '入队确认已收到，发送记录暂时无法读取。请刷新处理进度。';
    }
    await refreshProcessing();
  }

  Future<void> processingAction(
    Map<String, dynamic> job,
    String action, {
    String? displayName,
  }) {
    if (_disposed || closing) return Future.value();
    return _calls.run(() => _processingAction(job, action, displayName));
  }

  Future<void> resolveTextFailure(Map<String, dynamic> job, String action) {
    if (_disposed || closing) return Future.value();
    return _calls.run(() async {
      final id = job['request_id'] as String;
      final decision = job['text_failure_decision'];
      if (decision is! Map ||
          queueActionsInFlight.contains(id) ||
          decision[switch (action) {
                'retry_once' => 'can_retry',
                'keep_original' => 'can_keep_original',
                'change_service' => 'can_change_service',
                _ => '',
              }] !=
              true) {
        return;
      }
      final failedTask = decision['failed_task_id'];
      if (failedTask is! String || failedTask.isEmpty) return;
      final identity = currentTextServiceIdentity;
      if (action == 'change_service' &&
          (identity == null ||
              identity.isEmpty ||
              (identity == decision['provider_identity'] &&
                  !(decision['stage'] == 'segment' &&
                      (decision['cue_grouping_version'] ?? 1) == 1 &&
                      currentCueGroupingVersion == 2)))) {
        notice = '请先在设置中更换并保存文字服务，再回到此处明确继续。';
        _notify();
        return;
      }
      queueActionsInFlight.add(id);
      _notify();
      try {
        final result = await _write('queue_resolve_text_failure', {
          'request_id': id,
          'expected_revision': job['revision'],
          'failed_task_id': failedTask,
          'action': {
            action: {
              if (action == 'change_service') 'text_service_identity': identity,
            },
          },
        });
        if (result is! Map ||
            result['record'] is! Map ||
            result['job'] is! Map) {
          throw const FormatException('Invalid text failure decision receipt');
        }
        notice = action == 'keep_original'
            ? '已保存使用原文原声的选择，请查看制课进度。'
            : '已保存本次整理选择，请查看制课进度。';
      } catch (_) {
        pending = await outbox.pending();
        notice = '本次选择尚未确认，原请求编号已保留。请刷新任务状态后重试原选择。';
      } finally {
        queueActionsInFlight.remove(id);
        await refreshProcessing();
        _notify();
      }
    });
  }

  Future<void> _reloadAdmissionDiagnostics() async {
    try {
      final values = await outbox.admissionDiagnostics();
      pendingAdmissionNotices.clear();
      _resolvedAdmissionNotices.clear();
      for (final entry in values.entries) {
        if (entry.value['resolved'] == true) {
          _resolvedAdmissionNotices.add(entry.key);
        } else {
          pendingAdmissionNotices[entry.key] = entry.value['message'] as String;
        }
      }
    } catch (_) {
      /* Unknown pending entries remain visible. */
    }
  }

  Future<void> _resolveAdmissionDiagnostics() async {
    try {
      await outbox.resolveAdmissionFailures();
    } catch (_) {}
    await _reloadAdmissionDiagnostics();
  }

  /// Saved evidence only. This read never submits/resumes a job or journals a write.
  Future<Map<String, dynamic>> readAlignmentReview(String requestId) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    final value = await _query({
      'queue_alignment_review': {'request_id': requestId},
    });
    if (value is! Map ||
        value['request_id'] != requestId ||
        !const {'available', 'not_available'}.contains(value['status'])) {
      throw const FormatException('Invalid saved alignment review response');
    }
    return Map<String, dynamic>.from(value);
  }

  Future<AlignmentAudition> openAlignmentAudition(
    Map<String, dynamic> binding,
    int sentenceIndex, {
    Map<String, dynamic>? initialCommand,
  }) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    final factory = createAuditionDevice;
    if (factory == null) throw StateError('Audition device unavailable');
    final previous = _alignmentAudition;
    if (previous != null &&
        !previous.closed &&
        previous.error == null &&
        jsonEncode(previous.binding) == jsonEncode(binding)) {
      await previous.select(sentenceIndex);
      return previous;
    }
    final epoch = ++_auditionEpoch;
    _playbackEpoch++;
    late final AlignmentAudition owner;
    owner = AlignmentAudition(
      binding: Map<String, dynamic>.unmodifiable(binding),
      query: _query,
      createDevice: factory,
      initialCommand: initialCommand,
      isCurrent: () =>
          !_disposed &&
          !closing &&
          epoch == _auditionEpoch &&
          identical(_alignmentAudition, owner),
      pauseMain: () async {
        await previous?.close();
        if (!identical(_alignmentAudition, owner) || owner.closed) return;
        final material = materialId;
        final value = material == null
            ? <String, dynamic>{'audio_path': null, 'playing': false}
            : Map<String, dynamic>.from(
                await _query({
                  'playback': {
                    'material_id': material,
                    'intent': {'pause': <String, dynamic>{}},
                  },
                }) as Map,
              );
        if (!identical(_alignmentAudition, owner) || owner.closed) return;
        if (value['playing'] != false || material != materialId) {
          throw StateError('Main playback pause was superseded');
        }
        // Existing projection application confirms native pause and journals
        // dirty main progress asynchronously. No bookmark flush is awaited.
        if (material == null) {
          await device?.apply(value);
        } else {
          await _applyPlayback(value);
        }
      },
    );
    _alignmentAudition = owner;
    if (epoch != _auditionEpoch || owner.closed) return owner;
    await owner.open(sentenceIndex);
    return owner;
  }

  Future<Map<String, dynamic>> readSentenceStructure(
    String material,
    String sentence,
    String action,
    int? splitChar,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    return Map<String, dynamic>.from(
      await _query({
        'sentence_structure_draft': {
          'material_id': material,
          'sentence_id': sentence,
          'action': action,
          'split_char': splitChar,
        },
      }) as Map,
    );
  }

  Future<Map<String, dynamic>> adjustSentenceStructure(
    Map<String, dynamic> draft,
    String direction,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    return Map<String, dynamic>.from(
      await _query({
        'sentence_structure_adjust': {'draft': draft, 'direction': direction},
      }) as Map,
    );
  }

  Future<AlignmentAudition> listenSentenceStructure(
    Map<String, dynamic> draft,
    int part,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    final owner = await openAlignmentAudition(
      draft,
      0,
      initialCommand: {
        'sentence_structure_preview': {'draft': draft, 'part': part},
      },
    );
    if (!owner.closed) await owner.intent({'play': <String, dynamic>{}});
    return owner;
  }

  Future<void> saveSentenceStructure(
    Map<String, dynamic> draft,
    List<String> translations,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    final material = (draft['reference'] as Map)['material_id'];
    if (materialId != material) throw const WorkspaceClosing();
    if (playback != null) await playbackIntent({'pause': <String, dynamic>{}});
    final saved = Map<String, dynamic>.from(
      await _write('sentence_structure_save', {
        'material_id': material,
        'draft': draft,
        'translations': translations,
        'confirmed': true,
      }) as Map,
    );
    if (_disposed || closing || materialId != material) return;
    course = saved;
    playback = null;
    score = null;
    notice = '分合句已保存为当前课程修订；原稿和旧练习保留在历史。若原课有静音加工，请重新准备音频后播放。';
    try {
      await refresh();
    } catch (_) {
      notice = '分合句已保存；课程列表暂未刷新，请稍后刷新，无需重复保存。';
    }
    _notify();
  }

  /// Manual boundary drafts are computed and validated by shared Rust only.
  Future<Map<String, dynamic>> readSentenceBoundary(
    String material,
    String sentence,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    return Map<String, dynamic>.from(
      await _query({
        'sentence_boundary_draft': {
          'material_id': material,
          'sentence_id': sentence,
        },
      }) as Map,
    );
  }

  Future<Map<String, dynamic>> adjustSentenceBoundary(
    Map<String, dynamic> draft,
    String edge,
    String direction,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    return Map<String, dynamic>.from(
      await _query({
        'sentence_boundary_adjust': {
          'draft': draft,
          'edge': edge,
          'direction': direction,
        },
      }) as Map,
    );
  }

  Future<AlignmentAudition> listenSentenceBoundary(
    Map<String, dynamic> draft,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    final owner = await openAlignmentAudition(
      draft,
      0,
      initialCommand: {
        'sentence_boundary_preview': {'draft': draft},
      },
    );
    if (!owner.closed) await owner.intent({'play': <String, dynamic>{}});
    return owner;
  }

  Future<void> saveSentenceBoundary(Map<String, dynamic> draft) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    final material = draft['material_id'] as String;
    final result = Map<String, dynamic>.from(
      await _write('sentence_boundary_save', {
        'material_id': material,
        'draft': draft,
      }) as Map,
    );
    if (result['material_id'] != material || result['course'] is! Map) {
      throw const FormatException('Invalid sentence boundary save receipt');
    }
    if (_disposed || closing || materialId != material) return;
    course = Map<String, dynamic>.from(result['course'] as Map);
    notice = '句界已保存。';
    try {
      await playbackIntent({'snapshot': <String, dynamic>{}});
    } catch (_) {
      notice = '句界已保存，播放状态暂时无法刷新；可稍后重新打开课程。';
    }
    _notify();
  }

  Future<void> closeAlignmentAudition() {
    _auditionEpoch++;
    final owner = _alignmentAudition;
    if (owner == null) return Future.value();
    final closed = owner.close();
    return closed.then((_) {
      if (identical(_alignmentAudition, owner)) _alignmentAudition = null;
    });
  }

  /// The caller freezes payload/time at the explicit human decision. Reusing
  /// that payload after failure preserves the existing outbox UUID.
  Future<Map<String, dynamic>> confirmAlignmentTiming(
    Map<String, dynamic> payload,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    return Map<String, dynamic>.from(
      await _write('confirm_sentence_timing', payload) as Map,
    );
  }

  /// Only an explicit selection is journaled here. Rust owns eligibility,
  /// coverage, original audio verification and atomic derived publication.
  Future<Map<String, dynamic>> createAlignmentCourse(
    Map<String, dynamic> payload,
  ) async {
    if (!ready || _disposed || closing) throw const WorkspaceClosing();
    await closeAlignmentAudition();
    final result = Map<String, dynamic>.from(
      await _write('create_alignment_course', payload) as Map,
    );
    await _calls.run(() => _openAlignmentCourseResult(result));
    return result;
  }

  Future<void> _openAlignmentCourseResult(Map<String, dynamic> result) async {
    final id = result['material_id'];
    if (id is! String) {
      throw const FormatException('Missing published course identity');
    }
    await _openCourse(id);
    notice = (result['plan'] as Map?)?['complete_source_coverage'] == true
        ? '已生成并打开已确认句子课程，原阅读稿保留。'
        : '已生成并打开节选课程，未选择的内容仍保留在原阅读稿。';
    _notify();
  }

  Future<void> _processingAction(
    Map<String, dynamic> job,
    String action,
    String? displayName,
  ) async {
    final id = job['request_id'] as String;
    if (_disposed ||
        closing ||
        queueActionsInFlight.contains(id) ||
        !(job['allowed_actions'] as List? ?? []).contains(action)) {
      return;
    }
    if (action == 'resume') {
      try {
        _checkServiceState('queue_resume');
      } on SettingsPublicationFailure {
        notice = _serviceConfigurationLoading
            ? _configurationLoadingNotice
            : '服务设置尚未确认，请先检查设置后再继续原任务。';
        _notify();
        return;
      }
    }
    queueActionsInFlight.add(id);
    _notify();
    try {
      final result = await _query({
        'queue_$action': {
          'request_id': id,
          if (action == 'rename')
            'display_name': displayName
          else
            'expected_revision': job['revision'],
        },
      });
      if (action == 'delete' && result is Map && result['deleted'] == true) {
        // The ACK invalidates earlier snapshots before any diagnostic IO. A
        // failed refresh must not keep the deleted card or its blocker alive.
        _queueEpoch++;
        _queueProjection = null;
        processingJobs = processingJobs
            .where((job) => job['request_id'] != id)
            .toList();
        if (queueBlocker?['request_id'] == id) queueBlocker = null;
        if (lastSubmittedJobId == id) lastSubmittedJobId = null;
        _notify();
        final localClean = await _forgetTaskRecords(id);
        final cleanupPending =
            !localClean ||
            (result['cleanup_pending'] as int? ?? 0) > 0 ||
            result['cleanup_notice'] != null;
        notice = cleanupPending
            ? '任务记录已删除，课程保留；部分临时文件待清理。'
            : '任务记录和无用临时文件已清除，课程保留。';
        return;
      }
      if (action == 'rename' && result is Map) {
        final material =
            result['material_id'] ?? (job['result'] as Map?)?['material_id'];
        if (material is String && result['display_name'] is String) {
          _applyCourseName(material, result['display_name'] as String);
        }
      }
      notice = switch (action) {
        'cancel' => '停止请求已保存。实际状态请看任务卡片。',
        'delete' => '已从列表移除，课程和原文件保留。',
        'rename' => '名称已保存。',
        _ => '已请求继续原任务，请查看处理进度。',
      };
    } catch (_) {
      notice = action == 'rename'
          ? '名称未保存，请修改后重试。'
          : '任务状态可能已变化，请查看最新进度；原任务编号保留。';
    } finally {
      queueActionsInFlight.remove(id);
      await refreshProcessing();
      _notify();
    }
  }

  Future<bool> _forgetTaskRecords(String sourceId) async {
    var clean = true;
    final requestIds = <String>{sourceId};
    void collect(Iterable<PendingWrite> requests) {
      for (final request in requests) {
        if (request.route == 'queue_resolve_text_failure' &&
            request.payload['request_id'] == sourceId) {
          requestIds.add(request.id);
          continue;
        }
        if (request.route != 'confirm_sentence_timing' &&
            request.route != 'create_alignment_course') {
          continue;
        }
        final binding = request.payload['binding'];
        if (binding is Map && binding['source_request_id'] == sourceId) {
          requestIds.add(request.id);
        }
      }
    }

    collect(pending);
    collect(completedWrites.map((receipt) => receipt.request));
    // Persisted requests can outlive their page or the previous OS process.
    // Read both journals; one failed scan must not stop known exact cleanup.
    try {
      collect(await outbox.pending());
    } catch (_) {
      clean = false;
    }
    try {
      collect((await outbox.completed()).map((receipt) => receipt.request));
    } catch (_) {
      clean = false;
    }
    pending = pending
        .where((request) => !requestIds.contains(request.id))
        .toList();
    completedWrites = completedWrites
        .where((receipt) => !requestIds.contains(receipt.request.id))
        .toList();
    final log = runtimeLog;
    for (final requestId in requestIds) {
      try {
        if (!await outbox.forgetTask(requestId)) clean = false;
      } catch (_) {
        // Shared deletion already committed. Local failures only defer cleanup.
        clean = false;
      }
      if (log is ClientRuntimeLogTaskCleanup) {
        final cleanupLog = log as ClientRuntimeLogTaskCleanup;
        try {
          if (!await cleanupLog.forgetTask(requestId)) clean = false;
        } catch (_) {
          clean = false;
        }
      }
    }
    return clean;
  }

  Future<void> renameCourse(String id, String displayName) {
    if (_disposed || closing) return Future.value();
    return _calls.run(() async {
      try {
        final result = await _query({
          'rename_course': {'material_id': id, 'display_name': displayName},
        }) as Map;
        _applyCourseName(id, result['display_name'] as String);
        notice = '课程名称已保存。';
        if (queueProcessing) await refreshProcessing();
      } catch (_) {
        notice = '课程名称未保存，请修改后重试。';
      }
      _notify();
    });
  }

  Future<void> removeCourse(String id) {
    if (!ready || _disposed || closing) return Future.value();
    return run(() async {
      PendingWrite? request;
      // An explicit new deletion may follow a deliberate reimport. Completed
      // receipts belong to their old operation; only unknown pending work is
      // reused here. retry(oldRequest) still replays its exact saved receipt.
      for (final previous in await outbox.pending()) {
        if (previous.route == 'remove_course' &&
            previous.payload['material_id'] == id) {
          request = previous;
          break;
        }
      }
      final fresh = request == null;
      request ??= await outbox.begin('remove_course', {
        'material_id': id,
        'now_ms': DateTime.now().millisecondsSinceEpoch,
      });
      await _dispatch(request, newCourseRemoval: fresh);
    });
  }

  Future<void> _releaseCourseMedia(String id, {bool sharedPause = true}) async {
    if (materialId != id) return;
    await closeAlignmentAudition();
    if (materialId != id) return;
    if (sharedPause && playback != null) {
      await playbackIntent({'pause': <String, dynamic>{}});
      if (materialId != id) return;
      if (playback?['playing'] != false) {
        throw const NativePauseUnconfirmed();
      }
    }
    _playbackEpoch++;
    const detached = <String, dynamic>{'audio_path': null, 'playing': false};
    await device?.apply(detached);
    await onPlayback?.call(detached);
    // Pause can queue a final bookmark. Let it settle before removal collects
    // its exact retired UUIDs, rather than dispatching it after the course dies.
    await flushPlaybackProgress();
  }

  Future<dynamic> _dispatchCourseRemoval(
    PendingWrite request, {
    required bool fresh,
  }) async {
    final id = request.payload['material_id'] as String;
    final current = course;
    final previous = await outbox.completion(request);
    if (fresh && previous == null) await _releaseCourseMedia(id);
    final value =
        previous?.result ?? await _calls.run(() => api.write(request));
    if (value is! Map ||
        value['effect'] != 'deleted_local' ||
        value['request'] is! Map ||
        value['request']['request_id'] != request.id ||
        value['request']['material_id'] != id ||
        value['request']['now_ms'] != request.payload['now_ms'] ||
        value['replayed'] is! bool ||
        value['retired_request_ids'] is! List ||
        (value['retired_request_ids'] as List).any((id) => id is! String)) {
      throw const FormatException('Invalid course removal receipt');
    }
    // Reads admitted before the committed deletion cannot restore its old
    // course/review projection while receipt and file cleanup are still pending.
    _libraryEpoch++;
    if (fresh && previous == null && value['replayed'] != true) {
      // A fresh shared success is enough to retire the visible projection.
      // Receipt/file cleanup must not keep a deleted course on screen. Replayed
      // old removals still need the current-library reimport check below.
      _removeCourseListProjection(id);
      _unsavedProgress.remove(id);
      if (materialId == id && identical(course, current)) {
        course = null;
        playback = null;
        score = null;
      }
      _notify();
    }
    var cleanupPending =
        (value['cleanup_pending'] as int? ?? 0) > 0 ||
        value['cleanup_notice'] != null;
    try {
      await outbox.finish(request, result: value);
    } on OutboxCleanupPending catch (error) {
      _rememberCompletion(error.completion);
      cleanupPending = true;
    } on OutboxReceiptNotSaved catch (error) {
      _rememberCompletion(error.completion);
      cleanupPending = true;
    }
    final retired = (value['retired_request_ids'] as List)
        .cast<String>()
        .where((retiredId) => retiredId != request.id)
        .toSet();
    _queueEpoch++;
    _queueProjection = null;
    processingJobs = processingJobs
        .where((job) => !retired.contains(job['request_id']))
        .toList();
    if (retired.contains(queueBlocker?['request_id'])) queueBlocker = null;
    if (retired.contains(lastSubmittedJobId)) lastSubmittedJobId = null;
    _notify();
    for (final retiredId in retired) {
      try {
        if (!await _forgetTaskRecords(retiredId)) cleanupPending = true;
      } catch (_) {
        cleanupPending = true;
      }
    }
    List<Map<String, dynamic>>? savedLibrary;
    try {
      savedLibrary = (await _query({'library': <String, dynamic>{}}) as List)
          .cast<Map<String, dynamic>>();
      library = savedLibrary;
    } catch (_) {
      cleanupPending = true;
    }
    final reimported = savedLibrary?.any((item) => item['material_id'] == id);
    // A cached fresh receipt may describe an old deletion followed by a new
    // import. Only the current library can disambiguate that recovered receipt.
    final removeProjection =
        reimported == false ||
        (reimported == null &&
            fresh &&
            previous == null &&
            value['replayed'] != true);
    if (removeProjection) {
      _removeCourseListProjection(id);
      _unsavedProgress.remove(id);
      // Some local intents never reached Rust and cannot appear in its retired
      // UUID list. Clear exact course-bound intents only after confirming that
      // this deletion did not precede a new import of the same material.
      try {
        final localRequests = <PendingWrite>[
          ...await outbox.pending(),
          for (final completion in await outbox.completed()) completion.request,
        ];
        final localIds = localRequests
            .where(
              (item) =>
                  item.route != 'remove_course' &&
                  item.payload['material_id'] == id &&
                  !retired.contains(item.id),
            )
            .map((item) => item.id)
            .toSet();
        for (final localId in localIds) {
          if (!await _forgetTaskRecords(localId)) cleanupPending = true;
        }
      } catch (_) {
        cleanupPending = true;
      }
      if (materialId == id && identical(course, current)) {
        try {
          if (!fresh || previous != null) {
            // Recovered requests may already have removed shared playback.
            // The null native projection itself confirms pause before stop.
            await _releaseCourseMedia(id, sharedPause: false);
          }
          course = null;
          playback = null;
          score = null;
        } catch (_) {
          cleanupPending = true;
        }
      }
    }
    try {
      await refresh();
      if (queueProcessing) await refreshProcessing();
    } catch (_) {
      cleanupPending = true;
    }
    notice = reimported == true
        ? '已确认此前的课程删除；重新导入的课程保留。'
        : cleanupPending
        ? '课程已删除，原文件保留；部分本机记录或临时文件待清理。'
        : '课程及其学习记录已删除，原文件保留。';
    final retainedFiles = value['retained_unowned_files'];
    if (retainedFiles is int && retainedFiles > 0) {
      notice = '$notice 另有 $retainedFiles 个外部或归属未确认的媒体文件保留。';
    }
    _notify();
    return value;
  }

  void _removeCourseListProjection(String id) {
    library = library.where((item) => item['material_id'] != id).toList();
    reviews = reviews.where((entry) => entry['material_id'] != id).toList();
    if (reviewSummary['entries'] case final List entries) {
      reviewSummary = {
        ...reviewSummary,
        'entries': entries
            .where((entry) => entry is! Map || entry['material_id'] != id)
            .toList(),
      };
    }
  }

  void _applyCourseName(String id, String displayName) {
    _libraryEpoch++;
    library = [
      for (final item in library)
        if (item['material_id'] == id)
          {...item, 'display_name': displayName}
        else
          item,
    ];
    if (materialId == id) course = {...course!, 'display_name': displayName};
  }

  Future<void> openProcessingResult(String requestId) async {
    await run(() async {
      final value = await _query({
        'queue_get': {'request_id': requestId},
      }) as Map?;
      final result = value?['result'];
      if (result is! Map || result['material_id'] is! String) {
        notice = '任务尚无可打开的课程结果，请查看最新进度。';
        await refreshProcessing();
        return;
      }
      final id = result['material_id'] as String;
      course = Map<String, dynamic>.from(
        await _query({
          'course': {'material_id': id},
        }) as Map,
      );
      score = null;
      if (readingOnly) {
        playback = null;
        await device?.apply({'audio_path': null, 'playing': false});
      } else {
        await playbackIntent({'snapshot': <String, dynamic>{}});
      }
      await refresh();
      notice = '已打开任务保存的课程结果。';
    });
  }

  Future<void> refresh() {
    if (_disposed || closing) return Future.value();
    return _calls.run(_refresh);
  }

  Future<void> _refresh() async {
    final epoch = _libraryEpoch;
    final readEpoch = ++_libraryReadEpoch;
    try {
      final learning =
          await _query({'learning_settings': <String, dynamic>{}}) as Map;
      _applyLearningSettings(learning);
    } catch (_) {
      learningSettingsReadError = '学习设置暂时无法读取，请重试。';
      _notify();
      rethrow;
    }
    final nextLibrary = (await _query({'library': <String, dynamic>{}}) as List)
        .cast<Map<String, dynamic>>();
    if (_disposed || epoch != _libraryEpoch || readEpoch != _libraryReadEpoch) {
      return;
    }
    final nextReviewSummary = Map<String, dynamic>.from(
      await _query({
        'review_queue_summary': {
          'now_ms': DateTime.now().millisecondsSinceEpoch,
          'utc_offset_minutes': DateTime.now().timeZoneOffset.inMinutes,
        },
      }) as Map,
    );
    final nextPending = await outbox.pending();
    final nextCompleted = await outbox.completed();
    if (_disposed || epoch != _libraryEpoch || readEpoch != _libraryReadEpoch) {
      return;
    }
    library = nextLibrary;
    reviewSummary = nextReviewSummary;
    reviews = (nextReviewSummary['entries'] as List)
        .cast<Map<String, dynamic>>();
    await _reloadAdmissionDiagnostics();
    pending = nextPending;
    completedWrites = nextCompleted;
    _notify();
  }

  Future<void> openCourse(String id, {String? sentenceId}) async {
    await run(() => _openCourse(id, sentenceId: sentenceId));
  }

  Future<void> _openCourse(String id, {String? sentenceId}) async {
    course = Map<String, dynamic>.from(
      await _query({
        'course': {'material_id': id},
      }) as Map,
    );
    score = null;
    if (readingOnly) {
      playback = null;
      await device?.apply({'audio_path': null, 'playing': false});
      return;
    }
    await playbackIntent(
      sentenceId == null
          ? {'snapshot': <String, dynamic>{}}
          : {
              'select': {'sentence_id': sentenceId},
            },
    );
  }

  Future<void> submit(String input, bool composing) async {
    if (readingOnly || composing || currentSentence == null) return;
    await run(() async {
      score = Map<String, dynamic>.from(
        await _write('dictation', {
          'material_id': materialId,
          'sentence_id': currentSentence!['sentence_id'],
          'input': input,
          'composition_active': composing,
        }) as Map,
      );
      await refresh();
    });
  }

  Future<void> rate(String rating) async {
    if (readingOnly || currentSentence == null) return;
    await run(() async {
      await _write('rate', {
        'material_id': materialId,
        'sentence_id': currentSentence!['sentence_id'],
        'rating': rating,
        'utc_offset_minutes': DateTime.now().timeZoneOffset.inMinutes,
      });
      await refresh();
      notice = '复习记录已保存。';
    });
  }

  Future<void> importSubtitle(
    String path,
    String language, {
    String? audioPath,
    String? displayName,
    String? defaultDisplayName,
    String? textProcessing,
  }) async {
    await run(() async {
      final offlineText = isOfflineEnglishTextProcessing(textProcessing);
      final sentenceBoundariesV2 =
          textProcessing == offlineEnglishSentenceBoundariesV2;
      if (textProcessing != null &&
          (!offlineText ||
              !Platform.isWindows ||
              !queueProcessing ||
              language != 'en' ||
              !path.toLowerCase().endsWith('.txt'))) {
        throw const FormatException('本地英文划句仅支持 Windows 的英语 TXT 队列导入。');
      }
      final result = await _write(
        queueProcessing ? 'queue_import' : 'import',
        {
          'source_path': path,
          'language': language,
          'format': path.split('.').last.toLowerCase(),
          if (queueProcessing &&
              !path.toLowerCase().endsWith('.txt') &&
              audioPath != null &&
              audioPath.isNotEmpty) ...{
            'audio_path': audioPath,
            'subtitle_media_config': {
              'source_path': audioPath,
              'job_root': '${root.path}/subtitle-media',
              'decode': Platform.isWindows
                  ? {
                      'ffmpeg': runtimePaths['ffmpeg_path'] ?? '',
                      'ffprobe': runtimePaths['ffprobe_path'],
                      'job_root': '${root.path}/subtitle-decode',
                    }
                  : null,
            },
            if (Platform.isAndroid) 'native_subtitle_media': true,
          },
          if (path.toLowerCase().endsWith('.txt')) ...{
            'audio_path': audioPath,
            if (offlineText) 'text_processing': textProcessing,
            if (offlineText ||
                ((Platform.isAndroid || Platform.isWindows) &&
                    audioPath != null &&
                    audioPath.isNotEmpty &&
                    localAlignmentModelPath.isNotEmpty))
              'native_alignment_config': {
                'model_path': localAlignmentModelPath,
                'job_root': '${root.path}/alignment',
                if (sentenceBoundariesV2)
                  'evaluation': {
                    'sentence_boundaries_v2': {
                      'policy': {
                        'preferred_margin_ms': 100,
                        'minimum_quiet_ms': 32,
                        'speech_threshold_milli': 500,
                      },
                    },
                  }
                else if (offlineText)
                  'evaluation': 'complete_words_v1',
                if (localAcousticModelPath.isNotEmpty)
                  'acoustic': {'model_path': localAcousticModelPath},
                if (Platform.isWindows)
                  'decode': {
                    'ffmpeg': runtimePaths['ffmpeg_path'] ?? '',
                    'ffprobe': runtimePaths['ffprobe_path'],
                    'job_root': '${root.path}/alignment-decode',
                  },
              },
            'alignment_config': null,
          },
        },
        displayName: displayName,
        defaultDisplayName: defaultDisplayName,
      );
      if (queueProcessing) {
        await _accepted(result as Map);
        return;
      }
      final id = (result as Map)['material_id'] as String;
      await refresh();
      course = Map<String, dynamic>.from(
        await _query({
          'course': {'material_id': id},
        }) as Map,
      );
      if (readingOnly) {
        playback = null;
        await device?.apply({'audio_path': null, 'playing': false});
      } else {
        await playbackIntent({'snapshot': <String, dynamic>{}});
      }
      notice = readingOnly ? '阅读稿已保存在本机。' : '字幕已导入，可审查原文或继续整理文稿。';
    });
  }

  Map<String, dynamic> _newBatchReviewSelection() {
    final reviewer = (serviceConfig['routes'] as Map?)?['verify_equivalence'];
    return reviewer is String && reviewer.isNotEmpty
        ? {'mode': 'configured', 'thinking_recipe': 'enabled_v1'}
        : {'mode': 'disabled'};
  }

  Future<void> importAudio(
    String path,
    String language, {
    String? displayName,
    String? defaultDisplayName,
    String? preparationTargetLanguage,
  }) async {
    await run(() async {
      final queued =
          queueProcessing && (Platform.isWindows || Platform.isAndroid);
      final result = await _write(
        queued ? 'queue_audio' : 'import_audio',
        {
          'source_path': path,
          'language': language,
          if (queued && !windowsGpuOfflineSelected)
            'sentence_policy': 'sentence_first_v1',
          if (!windowsGpuOfflineSelected &&
              (preparationTargetLanguage != null ||
                  _newBatchReviewSelection()['mode'] == 'configured'))
            'preparation': {
              'target_language': preparationTargetLanguage ?? '',
              'translation_recipe': 'neighbor_context_v1',
              'batch_review': _newBatchReviewSelection(),
            },
          if (queued && Platform.isAndroid)
            'native_config': nativeAudioConfiguration
          else ...{
            'android_model_path': localWhisperModelPath,
            'whisper_config': {
              'runtime': windowsGpuWhisperSelected
                  ? (windowsLocalTextServicesSelected
                        ? 'whisper_cpp_cuda_v1'
                        : 'whisper_cpp_cuda_offline_v1')
                  : 'whisper_cpp_v1',
              'executable': runtimePaths['whisper_executable'] ?? '',
              'ffmpeg': runtimePaths['ffmpeg_path'] ?? '',
              'model_dir': localWhisperModelPath.isEmpty
                  ? ''
                  : File(localWhisperModelPath).parent.path,
              'model': localWhisperModelPath.isEmpty
                  ? ''
                  : File(localWhisperModelPath).uri.pathSegments.last,
              'job_root': '${root.path}/speech',
              'ffprobe_path': runtimePaths['ffprobe_path'],
              if (Platform.isWindows && localAlignmentModelPath.isNotEmpty)
                'offline_alignment': {
                  'model_path': localAlignmentModelPath,
                  'job_root': '${root.path}/offline-alignment',
                  if (localAcousticModelPath.isNotEmpty)
                    'acoustic': {'model_path': localAcousticModelPath},
                },
            },
          },
        },
        displayName: displayName,
        defaultDisplayName: defaultDisplayName,
      );
      if (queued) {
        await _accepted(result as Map);
        return;
      }
      final id = (result as Map)['material_id'] as String;
      course = Map<String, dynamic>.from(
        await _query({
          'course': {'material_id': id},
        }) as Map,
      );
      await refresh();
      await playbackIntent({'snapshot': <String, dynamic>{}});
      notice = windowsGpuOfflineSelected
          ? 'GPU 英文离线课程已保存，保留原文原声，不翻译。'
          : '语音文稿已导入，可继续整理与翻译。';
    });
  }

  Future<void> prepare(String targetLanguage) async {
    if (materialId == null) return;
    await run(() async {
      if (queueProcessing) {
        final receipt = await _write('queue_prepare', {
          'material_id': materialId,
          'target_language': targetLanguage,
          'batch_review': _newBatchReviewSelection(),
          'translation_recipe': 'neighbor_context_v1',
        }, displayName: course?['display_name'] as String?);
        await _accepted(receipt as Map);
        return;
      }
      course = Map<String, dynamic>.from(
        await _write('prepare', {
          'material_id': materialId,
          'target_language': targetLanguage,
          'batch_review': _newBatchReviewSelection(),
        }) as Map,
      );
      notice = '文稿与译文已保存。';
      await refresh();
    });
  }

  Future<void> attachMedia(String? path) async {
    if (materialId == null || readingOnly) return;
    await run(() async {
      await _write('attach', {
        'material_id': materialId,
        'source_path': path,
        'workspace_dir': '${root.path}/media',
        'ffmpeg_path': runtimePaths['ffmpeg_path'],
        'ffprobe_path': runtimePaths['ffprobe_path'],
      });
      await playbackIntent({'snapshot': <String, dynamic>{}});
      notice = '音频已准备好，可以开始学习。';
    });
  }

  Future<void> reviewSentence(String sentenceId, String action) async {
    if (materialId == null) return;
    await run(() async {
      final previousMaterial = materialId;
      if (playback != null) {
        await playbackIntent({'pause': <String, dynamic>{}});
      }
      course = Map<String, dynamic>.from(
        await _write('review', {
          'material_id': materialId,
          'sentence_id': sentenceId,
          'action': action,
        }) as Map,
      );
      playback = null;
      score = null;
      try {
        await refresh();
      } catch (_) {
        notice = '文稿已保存，资料列表暂时无法刷新。请稍后刷新资料；无需重新执行修改。';
        return;
      }
      notice = materialId != previousMaterial
          ? '已打开文稿的新修订，旧课程和练习记录仍然保留。请重新准备音频后学习。'
          : '文稿已更新，请重新准备音频后播放。';
    });
  }

  Future<void> saveSettings(
    Map<String, dynamic> config,
    Map<String, String> secrets,
    Map<String, dynamic> prefs,
  ) async {
    // Do not race an engine's pending settings restoration with a second
    // publication/rollback. Cancellation remains available while it finishes.
    if (_serviceConfigurationLoading) {
      notice = _configurationLoadingNotice;
      _notify();
      return;
    }
    await run(() async {
      final checkEpoch = ++_serviceAvailabilityEpoch;
      serviceAvailabilityChecking = false;
      serviceAvailabilityResults = [];
      serviceAvailabilityNotice = null;
      final store = SettingsStore(
        file: File('${root.path}/settings.json'),
        configure: _configure,
        newId: outbox.newId,
        loadSecrets: loadSecrets,
        saveSecrets: saveSecrets,
      );
      late SettingsPublication saved;
      try {
        saved = await store.save(
          previousServices: serviceConfig,
          services: config,
          secrets: secrets,
          preferences: prefs,
        );
      } on SettingsPublicationFailure catch (error) {
        _record(ClientLogEvent.settingsSaveFailed);
        _serviceConfigurationUncertain |=
            error.runtimeUncertain || error.publicationUncertain;
        rethrow;
      } catch (_) {
        _record(ClientLogEvent.settingsSaveFailed);
        rethrow;
      }
      _record(ClientLogEvent.settingsSaved);
      serviceConfig = saved.services;
      preferences = saved.preferences;
      serviceSettingsLoaded = true;
      serviceSettingsReadError = null;
      _serviceConfigurationUncertain = false;
      await _resolveAdmissionDiagnostics();
      await refreshProcessing();
      notice = '服务与模型设置已保存在这台设备。';
      _notify();
      await _checkSavedServices(saved.services, checkEpoch);
    });
  }

  bool _currentServiceCheck(int epoch) =>
      !_disposed && !closing && epoch == _serviceAvailabilityEpoch;

  /// A page leaving discards its in-flight presentation. The accepted save and
  /// immutable credentials remain published; a late reply cannot repopulate a
  /// newly opened settings page. No notify during widget disposal.
  void invalidateServiceAvailabilityCheck() {
    _serviceAvailabilityEpoch++;
    serviceAvailabilityChecking = false;
    serviceAvailabilityResults = [];
    serviceAvailabilityNotice = null;
    if (notice == '设置已保存，正在检查服务可用性…') {
      notice = '服务与模型设置已保存在这台设备。';
    }
  }

  Future<void> _checkSavedServices(
    Map<String, dynamic> services,
    int epoch,
  ) async {
    if (!_currentServiceCheck(epoch)) return;
    final checker = api;
    if (checker is! ServiceAvailabilityCheck) {
      serviceAvailabilityNotice = '当前入口不支持联网检查，服务可用性尚未检查。';
      return;
    }
    serviceAvailabilityChecking = true;
    notice = '设置已保存，正在检查服务可用性…';
    _notify();
    try {
      final keys = referencedServiceSecrets(
        services,
        await loadSecrets?.call() ?? {},
      );
      if (!_currentServiceCheck(epoch)) return;
      final results = await _calls.run(
        () =>
            (checker as ServiceAvailabilityCheck).checkServices(services, keys),
      );
      for (final result in results) {
        if (result['status'] != 'failed' && result['status'] != 'unavailable') {
          continue;
        }
        _record(
          ClientLogEvent.serviceCheckFailed,
          code: result['code'] as String?,
          httpStatus: result['http_status'] as int?,
          vendorRequestId: result['request_id'] as String?,
          vendorCode: result['provider_code'] as String?,
          wsCloseCode: result['ws_close_code'] as int?,
          wsMessageType: result['ws_message_type'] as String?,
        );
      }
      if (!_currentServiceCheck(epoch)) return;
      serviceAvailabilityResults = results;
      serviceAvailabilityNotice = results.isEmpty
          ? '没有需要联网检查的服务。'
          : '服务检查已结束，逐项结果如下；设置已保存。';
      notice = '服务与模型设置已保存，服务检查结果见下方。';
    } catch (_) {
      _record(ClientLogEvent.serviceCheckFailed);
      if (!_currentServiceCheck(epoch)) return;
      // A connectivity/reporting failure cannot undo a completed publication or
      // turn a usable saved configuration into uncertain runtime state.
      serviceAvailabilityNotice = '联网检查未完成，请查看网络连接后再保存检查；已保存的设置仍可使用。';
      notice = '设置已保存，联网检查未完成。';
    } finally {
      if (_currentServiceCheck(epoch)) {
        serviceAvailabilityChecking = false;
        _notify();
      }
    }
  }

  Future<void> saveLearningTarget(String percentText) async {
    final percent = double.tryParse(percentText.trim());
    if (percent == null || !percent.isFinite) {
      notice = '请输入目标保持率的百分比。';
      _notify();
      return;
    }
    await run(() async {
      final value = await _write('set_learning_settings', {
        'desired_retention': percent / 100,
      }) as Map;
      _applyLearningSettings(value);
      notice = '学习目标已保存，之后的复习安排使用这一目标。';
    });
  }

  void _applyLearningSettings(Map value) {
    desiredRetention = (value['desired_retention'] as num).toDouble();
    studyLimits = Map<String, dynamic>.from(
      value['study_limits'] as Map? ??
          {'new_per_day': null, 'review_per_day': null},
    );
    learningSettingsLoaded = true;
    learningSettingsReadError = null;
  }

  Future<void> saveStudyLimits(String newText, String reviewText) async {
    int? parse(String text) =>
        text.trim().isEmpty ? null : int.tryParse(text.trim());
    final fresh = parse(newText), review = parse(reviewText);
    if ((newText.trim().isNotEmpty && fresh == null) ||
        (reviewText.trim().isNotEmpty && review == null) ||
        [
          fresh,
          review,
        ].whereType<int>().any((value) => value < 0 || value > 0xffffffff)) {
      notice = '请输入非负整数，留空表示不限。';
      _notify();
      return;
    }
    await run(() async {
      final value = await _write('set_study_limits', {
        'new_per_day': fresh,
        'review_per_day': review,
      }) as Map;
      _applyLearningSettings(value);
      await refresh();
      notice = '每日安排已保存，手动练习仍可继续。';
    });
  }

  Future<void> retry(PendingWrite request) async {
    await run(() async {
      _checkServiceState(request.route);
      if (request.route == 'create_alignment_course') {
        await closeAlignmentAudition();
      }
      final known = await outbox.completion(request);
      if (known == null &&
          !(await outbox.pending()).any((value) => value.id == request.id)) {
        // A stale widget cannot turn a removed intent into a fresh dispatch.
        // Successful cleanup keeps no unbounded cache of business results.
        await refresh();
        notice = '该请求已不在待确认记录中，请查看本地资料。';
        return;
      }
      final result = await _dispatch(request);
      if (request.route == 'remove_course') return;
      if (request.route == 'queue_resolve_text_failure') {
        await refreshProcessing();
        notice = '已核对并保存原来的整理选择，请查看任务进度。';
        return;
      }
      if (request.receiptKind == WriteReceiptKind.queueAdmission) {
        await _accepted(result as Map);
        return;
      }
      if (request.route == 'create_alignment_course') {
        await _openAlignmentCourseResult(
          Map<String, dynamic>.from(result as Map),
        );
        return;
      }
      await refresh();
      if (request.route == 'import' || request.route == 'import_audio') {
        course = Map<String, dynamic>.from(
          await _query({
            'course': {'material_id': (result as Map)['material_id']},
          }) as Map,
        );
      }
      if (materialId != null) {
        course = Map<String, dynamic>.from(
          await _query({
            'course': {'material_id': materialId},
          }) as Map,
        );
      }
      notice = '已使用原请求恢复。';
    });
  }

  Future<dynamic> _write(
    String route,
    Map<String, dynamic> payload, {
    bool preserveQueuedProgress = false,
    void Function()? onIntentPersisted,
    String? displayName,
    String? defaultDisplayName,
  }) async {
    if (!preserveQueuedProgress) _calls.check();
    _checkServiceState(route);
    final request = await outbox.begin(
      route,
      payload,
      receiptKind: isQueueSubmission(route)
          ? WriteReceiptKind.queueAdmission
          : WriteReceiptKind.businessResult,
      displayName: displayName,
      defaultDisplayName: defaultDisplayName,
    );
    onIntentPersisted?.call();
    // A bookmark queued before close still gets its own durable intent. It
    // must not dispatch after the owner closes or claim a retry without an ID.
    if (preserveQueuedProgress && closing) throw const WorkspaceClosing();
    return _dispatch(request);
  }

  Future<dynamic> _dispatch(
    PendingWrite request, {
    bool newCourseRemoval = false,
  }) async {
    if (request.route == 'remove_course') {
      return _dispatchCourseRemoval(request, fresh: newCourseRemoval);
    }
    final previous = await outbox.completion(request);
    pendingAdmissionNotices.remove(request.id);
    _resolvedAdmissionNotices.remove(request.id);
    await outbox.clearAdmissionFailure(request.id);
    if (request.route == 'queue_resolve_text_failure' &&
        !(request.payload['action'] as Map).containsKey('keep_original')) {
      _checkServiceState('queue_resume');
    }
    final dynamic result;
    try {
      result = previous == null
          ? await _calls.run(() => api.write(request))
          : previous.result;
    } on MediaConfigurationFailure catch (error) {
      if (request.receiptKind == WriteReceiptKind.queueAdmission) {
        pendingAdmissionNotices[request.id] = error.message;
        try {
          await outbox.recordAdmissionFailure(
            request,
            error.code,
            error.message,
          );
        } catch (_) {}
        _record(
          ClientLogEvent.taskFailed,
          code: error.code,
          requestId: request.id,
        );
      }
      // Keep the exact original request. No unknown acknowledgement is erased
      // or retried automatically merely because another request was rejected.
      rethrow;
    }
    try {
      await outbox.finish(request, result: result);
    } on OutboxCleanupPending catch (error) {
      _rememberCompletion(error.completion);
    } on OutboxReceiptNotSaved catch (error) {
      _rememberCompletion(error.completion);
    }
    return result;
  }

  void _rememberCompletion(CompletedWrite completion) {
    completedWrites = [
      ...completedWrites.where(
        (value) => value.request.id != completion.request.id,
      ),
      completion,
    ];
    pending = pending
        .where((value) => value.id != completion.request.id)
        .toList();
    _notify();
  }

  /// Only journal IO is retried. No API or native business operation is called.
  Future<void> cleanupCompleted(CompletedWrite completion) async {
    await run(() async {
      try {
        await outbox.finish(completion.request, result: completion.result);
      } on OutboxCleanupPending catch (error) {
        _rememberCompletion(error.completion);
      } on OutboxReceiptNotSaved catch (error) {
        _rememberCompletion(error.completion);
      }
      await refresh();
    });
  }

  void _checkServiceState(String route) {
    if (_serviceConfigurationUncertain &&
        const {
          'import',
          'import_audio',
          'prepare',
          'queue_import',
          'queue_prepare',
          'queue_audio',
          'queue_resume',
        }.contains(route)) {
      throw const SettingsPublicationFailure(runtimeUncertain: true);
    }
  }

  Future<void> playbackIntent(Map<String, dynamic> intent) {
    if (_disposed || closing) return Future.value();
    final owner = _alignmentAudition;
    if (owner == null) return _calls.run(() => _playbackIntent(intent));
    final epoch = _auditionEpoch;
    final stopped = owner.close();
    return _calls.run(() async {
      await stopped;
      if (epoch != _auditionEpoch || _disposed || closing) return;
      if (identical(_alignmentAudition, owner)) _alignmentAudition = null;
      await _playbackIntent(intent);
    });
  }

  Future<void> _playbackIntent(Map<String, dynamic> intent) async {
    final material = materialId;
    if (material == null) return;
    final epoch = ++_playbackEpoch;
    final value = Map<String, dynamic>.from(
      await _query({
        'playback': {'material_id': material, 'intent': intent},
      }) as Map,
    );
    if (_disposed ||
        closing ||
        epoch != _playbackEpoch ||
        materialId != material) {
      return;
    }
    await _applyPlayback(value);
  }

  Future<void> playbackEvent(PlaybackDeviceEvent event) {
    if (_disposed ||
        closing ||
        _alignmentAudition != null ||
        _mediaSyncMaterialId == event.binding.materialId) {
      return Future.value();
    }
    return _calls.run(() => _playbackEvent(event));
  }

  Future<void> _playbackEvent(PlaybackDeviceEvent event) async {
    final binding = event.binding;
    if (materialId != binding.materialId ||
        playback?['generation'] != binding.generation ||
        playback?['playing'] != true) {
      return;
    }
    final epoch = event.ended ? ++_playbackEpoch : _playbackEpoch;
    final value = Map<String, dynamic>.from(
      await _query({
        'playback': {'material_id': binding.materialId, 'intent': event.intent},
      }) as Map,
    );
    if (_disposed ||
        closing ||
        epoch != _playbackEpoch ||
        materialId != binding.materialId ||
        playback?['generation'] != binding.generation) {
      return;
    }
    await _applyPlayback(value);
  }

  void playbackDiagnostic() {
    if (_disposed) return;
    _record(ClientLogEvent.playbackDiagnostic);
  }

  void playbackFailure(Object error) {
    if (_disposed) return;
    _record(
      ClientLogEvent.playbackFailed,
      code: error is NativePauseUnconfirmed
          ? 'client.playback_pause_unconfirmed'
          : null,
      pausePhase: error is NativePauseUnconfirmed ? error.phase : null,
      pauseElapsedMs: error is NativePauseUnconfirmed ? error.elapsedMs : null,
      pauseFailureKind: error is NativePauseUnconfirmed
          ? error.failureKind
          : null,
    );
    notice = error is NativePauseUnconfirmed
        ? nativePauseUnconfirmedNotice
        : '当前媒体无法完整播放，请检查文件编码或更换文件。';
    _notify();
  }

  /// Invalidate every response already dispatched before the native file closed.
  void invalidateDevicePlayback() {
    _playbackEpoch++;
  }

  Future<void> _applyPlayback(Map<String, dynamic> value) async {
    if (_disposed || closing) return;
    final epoch = _playbackEpoch;
    final previous = playback;
    final changed =
        previous == null ||
        const [
          'material_id',
          'sentence_id',
          'mode',
          'pending_mode',
          'playing',
          'rate',
          'audio_path',
          'source_path',
        ].any((key) => previous[key] != value[key]);
    if (previous?['sentence_id'] != value['sentence_id']) score = null;
    playback = value;
    await device?.apply(value);
    if (_disposed || closing || epoch != _playbackEpoch) return;
    await onPlayback?.call(value);
    if (_disposed || closing || epoch != _playbackEpoch) return;
    if (value['progress_dirty'] == true) _savePlaybackLater(value);
    if (changed) _notify();
  }

  void _savePlaybackLater(Map<String, dynamic> view) {
    final payload = <String, dynamic>{
      for (final field in const [
        'material_id',
        'sentence_id',
        'position_ms',
        'mode',
        'pending_mode',
        'rate',
      ])
        field: view[field],
    };
    _progressWrites = _progressWrites
        .then((_) async {
          var intentPersisted = false;
          final material = payload['material_id'] as String;
          try {
            await _write(
              'save_playback',
              payload,
              preserveQueuedProgress: true,
              onIntentPersisted: () {
                intentPersisted = true;
                _unsavedProgress.remove(material);
              },
            );
          } catch (_) {
            if (!intentPersisted) _unsavedProgress[material] = payload;
            if (!_disposed) {
              notice ??= intentPersisted
                  ? '播放位置暂未保存，可在进度页使用原请求重试。'
                  : '播放位置尚未保存在本机，关闭时会再次尝试保存。';
              try {
                pending = await outbox.pending();
              } catch (_) {}
              _notify();
            }
          }
        })
        .catchError((Object _) {});
    unawaited(_progressWrites);
  }

  /// Graceful close/acceptance can await IO; audio ticks never wait for it.
  Future<void> flushPlaybackProgress() => _progressWrites;

  Future<void> pollEvents() {
    if (_disposed || closing || _polling || !ready) return Future.value();
    return _calls.run(_pollEvents);
  }

  Future<void> _pollEvents() async {
    _polling = true;
    try {
      final values = await _query({
        'events_since': {'seq': _sequence},
      }) as List;
      if (_disposed) return;
      _foldEvents(values.cast<Map<String, dynamic>>());
    } catch (_) {
      // The command result remains authoritative; a transient event read cannot
      // turn an unfinished operation into success or synthesize percentages.
    } finally {
      if (queueProcessing) await _observeProcessing();
      _polling = false;
    }
  }

  /// Lifecycle pause must bypass the user-command busy gate: preparation can
  /// run while another course is playing, and background audio must stop now.
  Future<void> pauseForLifecycle() async {
    if (_disposed || closing) return;
    await closeAlignmentAudition();
    if (playback == null) return;
    try {
      await playbackIntent({'pause': <String, dynamic>{}});
    } catch (_) {
      await device?.apply({'audio_path': null, 'playing': false});
    }
  }

  Future<void> run(Future<void> Function() operation) {
    if (busy || _disposed || closing) return Future.value();
    return _calls.run(() => _run(operation));
  }

  Future<void> _run(Future<void> Function() operation) async {
    busy = true;
    notice = null;
    _notify();
    try {
      await operation();
    } catch (error) {
      notice =
          error is SettingsPublicationFailure && _serviceConfigurationLoading
          ? _configurationLoadingNotice
          : error is NativePauseUnconfirmed
          ? nativePauseUnconfirmedNotice
          : error is MediaConfigurationFailure
          ? error.message
          : error is SettingsPublicationFailure
          ? (error.validationMessage != null
                ? '服务配置校验失败：${error.validationMessage} 设置未能保存。${_serviceConfigurationUncertain ? '请重新保存服务设置后再进行制课，本地课程仍可浏览。' : '之前已保存的设置仍保留。'}'
                : _serviceConfigurationUncertain
                ? '设置未能完整保存。请重新保存服务设置后再进行制课，本地课程仍可浏览。'
                : '设置未能保存，之前的服务与密钥仍保留。请重试。')
          : error is WorkspaceCancelled
          ? '已停止当前处理；记录保留，可稍后继续。'
          : '操作未完成。请检查服务设置或连接；未确认的请求保留原编号，可在进度页重试。';
      try {
        pending = await outbox.pending();
      } catch (_) {}
    } finally {
      busy = false;
      _notify();
    }
  }

  /// Explicit user action only; no native command or service request is made.
  Future<String?> readRuntimeLog() async {
    try {
      return await runtimeLog.read();
    } catch (_) {
      if (!_disposed) {
        notice = '运行日志暂时无法读取，请稍后重试。';
        _notify();
      }
      return null;
    }
  }

  Future<File> exportCourse() => _calls.run(_exportCourse);

  Future<File> _exportCourse() async {
    final data = await _query({
      'export': {'material_id': materialId},
    });
    final file = File('${root.path}/course-$materialId.json');
    return file.writeAsString(
      const JsonEncoder.withIndent('  ').convert(data),
      flush: true,
    );
  }

  void _notify() {
    if (closing && _closeFuture != null) notice = '正在保存并关闭，请稍候。';
    if (!_disposed) notifyListeners();
  }

  Future<dynamic> _query(Map<String, dynamic> command) =>
      _calls.run(() => api.query(command));

  Future<void> _configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) => _calls.run(() => api.configure(config, secrets));

  Future<void> _disposeDevice() => _deviceDisposal ??= _disposeDeviceAttempt();

  Future<void> _disposeDeviceAttempt() async {
    try {
      await device?.dispose();
    } catch (_) {
      _deviceDisposal = null;
      rethrow;
    }
  }

  /// The synchronous barrier precedes all awaits. Native shutdown is issued
  /// before draining ASR/configuration calls so it can interrupt their owner.
  /// Successful accepted writes still finish their original local receipt.
  Future<void> close() {
    if (_closeFuture case final pendingClose?) return pendingClose;
    _record(ClientLogEvent.closeRequested);
    final completion = Completer<void>();
    _closeFuture = completion.future;
    final auditionClose = closeAlignmentAudition();
    _calls.seal();
    invalidateServiceAvailabilityCheck();
    ready = false;
    _eventStreamEpoch++;
    _playbackEpoch++;
    _queueEpoch++;
    _eventPoll?.cancel();
    _eventReconnect?.cancel();
    notice = '正在保存并关闭，请稍候。';
    _notify();
    _close(auditionClose).then<void>(
      (_) => completion.complete(),
      onError: (Object error, StackTrace stack) =>
          completion.completeError(error, stack),
    );
    return completion.future;
  }

  Future<void> _close(Future<void> auditionClose) async {
    try {
      final owner = api;
      final nativeStop = owner is WorkspaceSessionOwner
          ? Future<void>.sync((owner as WorkspaceSessionOwner).closeSession)
          : Future<void>.value();
      final stream = _eventStream;
      _eventStream = null;
      await Future.wait<void>([
        nativeStop,
        if (stream != null) stream.cancel(),
        _disposeDevice(),
        auditionClose,
        _calls.drain(),
        flushPlaybackProgress(),
      ]);
      // Persist only. No native call or business retry is allowed after close.
      // Same-payload begin reuses a published original UUID if a prior IO reply
      // was uncertain. Failure keeps the latest payload for the next close.
      for (final entry in _unsavedProgress.entries.toList()) {
        await outbox.begin('save_playback', entry.value);
        if (identical(_unsavedProgress[entry.key], entry.value)) {
          _unsavedProgress.remove(entry.key);
        }
      }
      _record(ClientLogEvent.sessionClosed);
    } catch (_) {
      _record(ClientLogEvent.closeFailed, code: _loggedRuntimeFailureCode);
      _closeFuture = null;
      notice = [
        '关闭尚未完成，窗口已保留；原任务不会重新派发，请稍后重试关闭。',
        ?runtimeFailureNotice,
      ].join('\n');
      _notify();
      rethrow;
    }
  }

  @override
  void dispose() {
    unawaited(closeAlignmentAudition());
    invalidateServiceAvailabilityCheck();
    _disposed = true;
    _eventStreamEpoch++;
    _eventPoll?.cancel();
    _eventReconnect?.cancel();
    unawaited(_eventStream?.cancel());
    unawaited(_disposeDevice());
    super.dispose();
  }
}
