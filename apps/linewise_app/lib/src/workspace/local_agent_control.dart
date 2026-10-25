import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../shell/nav_model.dart';
import 'controller.dart';
import 'platform.dart';

/// Explicit local acceptance mode. Normal launches never construct this bridge.
/// The workspace must be inside the selected control directory: this mode cannot
/// attach a second writer to the user's regular database.
class LocalAgentOptions {
  LocalAgentOptions(this.control, this.workspace);
  final Directory control;
  final Directory workspace;

  static LocalAgentOptions? parse(List<String> arguments) {
    final controls = arguments
        .where((a) => a.startsWith('--agent-control-dir='))
        .toList();
    final roots = arguments
        .where((a) => a.startsWith('--agent-workspace-root='))
        .toList();
    if (controls.isEmpty && roots.isEmpty) return null;
    if (!Platform.isWindows || controls.length != 1 || roots.length > 1) {
      throw const FormatException('agent.invalid_launch');
    }
    String localPath(String value) {
      if (!RegExp(r'^[a-zA-Z]:[\\/]').hasMatch(value) ||
          value.startsWith(r'\\')) {
        throw const FormatException('agent.absolute_local_path_required');
      }
      return Directory(value).absolute.path.replaceAll('\\', '/');
    }

    final control = localPath(
      controls.single.substring('--agent-control-dir='.length),
    );
    final workspace = roots.isEmpty
        ? '$control/workspace'
        : localPath(roots.single.substring('--agent-workspace-root='.length));
    final prefix = control.endsWith('/') ? control : '$control/';
    if (!workspace.toLowerCase().startsWith(prefix.toLowerCase())) {
      throw const FormatException('agent.workspace_must_be_private');
    }
    // Resolve .. before enforcing containment, without requiring directories.
    final normalizedControl = Directory(control).uri
        .normalizePath()
        .toFilePath();
    final normalizedRoot = Directory(workspace).uri
        .normalizePath()
        .toFilePath();
    final normalizedPrefix =
        '${normalizedControl.replaceAll('\\', '/').replaceAll(RegExp(r'/$'), '')}/';
    if (!normalizedRoot
        .replaceAll('\\', '/')
        .toLowerCase()
        .startsWith(normalizedPrefix.toLowerCase())) {
      throw const FormatException('agent.workspace_must_be_private');
    }
    final controlResult = normalizedControl.replaceAll(RegExp(r'[\\/]+$'), '');
    final rootResult = normalizedRoot.replaceAll(RegExp(r'[\\/]+$'), '');
    if (!rootResult
        .replaceAll('\\', '/')
        .toLowerCase()
        .startsWith('${controlResult.replaceAll('\\', '/').toLowerCase()}/')) {
      throw const FormatException('agent.workspace_must_be_private');
    }
    return LocalAgentOptions(Directory(controlResult), Directory(rootResult));
  }
}

Future<WorkspaceController> createAgentWorkspace(
  LocalAgentOptions options,
  ShellNav nav,
) async {
  final root = options.workspace;
  final settings = File('${root.path}/settings.json');
  final manifest = File('${options.control.path}/prepared-inputs.json');
  if (!await settings.exists() || !await manifest.exists()) {
    throw const FormatException('agent.prepared_configuration_required');
  }
  final prepared = jsonDecode(await manifest.readAsString()) as Map;
  final allowedSources = (prepared['sources'] as List).cast<String>().toSet();
  if (allowedSources.isEmpty) {
    throw const FormatException('agent.sources_required');
  }
  final environment = Map<String, String>.from(Platform.environment);
  final controller = await createLocalWorkspace(
    rootOverride: root,
    environmentSecrets: environment,
  );
  final bridge = LocalAgentControl(
    options.control,
    controller,
    nav,
    allowedSources,
    environmentSecrets: environment,
  );
  await bridge.start();
  return controller;
}

/// A file inbox, without a socket, shell execution, arbitrary
/// native commands or retries. A request is claimed before dispatch; after a
/// crash its claim is preserved for inspection and is never sent again.
class LocalAgentControl {
  LocalAgentControl(
    this.directory,
    this.controller,
    this.nav,
    this.allowedSources, {
    this.environmentSecrets = const {},
  });
  final Directory directory;
  final WorkspaceController controller;
  final ShellNav nav;
  final Set<String> allowedSources;
  final Map<String, String> environmentSecrets;
  Timer? _timer;
  bool _polling = false;
  String? _lastProjection;
  Future<void> _observations = Future.value();

  Map<String, dynamic> snapshot() => {
    'pid': pid,
    'workspace': controller.root.path,
    'ready': controller.ready,
    'busy': controller.busy,
    'closing': controller.closing,
    'service_settings_loaded': controller.serviceSettingsLoaded,
    'service_settings_loading': controller.serviceSettingsLoading,
    'runtime_paths_loaded': controller.runtimePaths.isNotEmpty,
    'runtime_paths_notice': controller.runtimePathsNotice,
    'service_models': [
      for (final p in controller.serviceConfig['profiles'] as List? ?? [])
        {
          'id': (p as Map)['id'],
          'endpoint': p['endpoint'],
          'model': p['model'],
        },
    ],
    'service_routes': controller.serviceConfig['routes'],
    'file_asr_route': (controller.serviceConfig['speech'] as Map?)?['routes'],
    'local_models': {
      'whisper': controller.localWhisperModelPath,
      'ctc': controller.localAlignmentModelPath,
      'silero': controller.localAcousticModelPath,
    },
    'notice': controller.notice,
    'queue_notice': controller.queueNotice,
    'last_submitted_job_id': controller.lastSubmittedJobId,
    'queue_depth': controller.queueDepth,
    'jobs': controller.processingJobs,
    'pending_request_ids': controller.pending.map((p) => p.id).toList(),
    'events': controller.events,
    'page': nav.current.name,
    'material_id': controller.materialId,
    'sentence_count': controller.sentences.length,
  };

  Future<void> start() async {
    for (final name in ['requests', 'claimed', 'responses']) {
      await Directory('${directory.path}/$name').create(recursive: true);
    }
    await File('${directory.path}/bridge-ready.json').writeAsString(
      jsonEncode({
        'pid': pid,
        'utc': DateTime.now().toUtc().toIso8601String(),
        'workspace': controller.root.path,
        'transport': 'explicit-local-file-inbox-v1',
        'network_listener': false,
        'source_count': allowedSources.length,
      }),
      flush: true,
    );
    controller.addListener(_observe);
    _observe();
    _timer = Timer.periodic(
      const Duration(milliseconds: 500),
      (_) => unawaited(poll().catchError((Object _) {})),
    );
  }

  void _observe() {
    final projection = snapshot();
    final observedUtc = DateTime.now().toUtc().toIso8601String();
    final encoded = jsonEncode(projection);
    if (encoded == _lastProjection) return;
    _lastProjection = encoded;
    _observations = _observations
        .then((_) async {
          await File('${directory.path}/projections.jsonl').writeAsString(
            '${jsonEncode({'observed_utc': observedUtc, 'projection': projection})}\n',
            mode: FileMode.append,
            flush: true,
          );
        })
        .catchError((Object _) {});
    if (controller.closing) unawaited(close());
  }

  Future<void> _write(String relative, Object value) async {
    final file = File('${directory.path}/$relative');
    final staged = File('${file.path}.tmp');
    await staged.writeAsString(jsonEncode(value), flush: true);
    if (await file.exists()) {
      throw const FormatException('agent.response_exists');
    }
    await staged.rename(file.path);
  }

  Future<void> poll() async {
    if (_polling || controller.closing) return;
    _polling = true;
    try {
      final files = await Directory('${directory.path}/requests')
          .list(followLinks: false)
          .toList();
      files.sort((a, b) => a.path.compareTo(b.path));
      for (final entity in files) {
        if (entity is! File) continue;
        final name = entity.uri.pathSegments.last;
        if (!RegExp(r'^[a-zA-Z0-9_-]{1,80}\.json$').hasMatch(name)) continue;
        final claimed = File('${directory.path}/claimed/$name');
        if (await claimed.exists() ||
            await File('${directory.path}/responses/$name').exists()) {
          continue;
        }
        await entity.rename(claimed.path);
        Map<String, dynamic> response;
        try {
          if (await claimed.length() > 128 * 1024) {
            throw const FormatException('agent.request_too_large');
          }
          final request =
              jsonDecode(await claimed.readAsString()) as Map<String, dynamic>;
          if (request.keys.any((k) => !{'action', 'params'}.contains(k))) {
            throw const FormatException('agent.invalid_request');
          }
          final result = await execute(
            request['action'] as String,
            Map<String, dynamic>.from(request['params'] as Map? ?? {}),
          );
          response = {'ok': true, 'result': result};
        } catch (_) {
          response = {
            'ok': false,
            'error': 'agent.action_failed',
            'snapshot': snapshot(),
          };
        }
        await _write('responses/$name', {
          'request_file': name,
          'responded_utc': DateTime.now().toUtc().toIso8601String(),
          'pid': pid,
          ...response,
        });
      }
    } finally {
      _polling = false;
    }
  }

  Future<dynamic> execute(String action, Map<String, dynamic> params) async {
    switch (action) {
      case 'snapshot':
        if (params.isNotEmpty) {
          throw const FormatException('agent.invalid_request');
        }
        await controller.refreshProcessing();
        return snapshot();
      case 'import_audio':
        if (params.keys.any(
          (k) => !{
            'source_path',
            'language',
            'target_language',
            'display_name',
          }.contains(k),
        )) {
          throw const FormatException('agent.invalid_request');
        }
        final source = params['source_path'] as String;
        if (!allowedSources.contains(source) ||
            !controller.ready ||
            controller.busy ||
            !controller.serviceSettingsLoaded ||
            controller.serviceSettingsLoading) {
          throw const FormatException('agent.import_not_ready');
        }
        await controller.refreshProcessing();
        if (_hasUnsettledJob) {
          throw const FormatException('agent.previous_course_unsettled');
        }
        final before = controller.lastSubmittedJobId;
        await controller.importAudio(
          source,
          params['language'] as String? ?? 'en',
          displayName: params['display_name'] as String?,
          preparationTargetLanguage:
              params['target_language'] as String? ?? 'zh',
        );
        final submitted = controller.lastSubmittedJobId;
        if (submitted == null || submitted == before) {
          throw const FormatException('agent.admission_not_confirmed');
        }
        nav.selectRoot(ShellPageId.progress);
        return {'request_id': submitted, 'snapshot': snapshot()};
      case 'reload_configuration':
        if (params.isNotEmpty ||
            controller.busy ||
            controller.serviceSettingsLoading) {
          throw const FormatException('agent.configuration_not_ready');
        }
        await controller.refreshProcessing();
        if (_hasUnsettledJob) {
          throw const FormatException('agent.previous_course_unsettled');
        }
        // Existing settings restoration validates and republishes without probes.
        await controller.reloadServiceSettings();
        return snapshot();
      case 'persist_current_settings':
        if (params.isNotEmpty ||
            controller.busy ||
            !controller.serviceSettingsLoaded ||
            controller.serviceSettingsLoading) {
          throw const FormatException('agent.configuration_not_ready');
        }
        await controller.refreshProcessing();
        if (_hasUnsettledJob) {
          throw const FormatException('agent.previous_course_unsettled');
        }
        final stored =
            await controller.loadSecrets?.call() ?? <String, String>{};
        final resolved = resolveRuntimeServiceSecrets(
          controller.serviceConfig,
          stored,
          environmentSecrets,
        );
        final requiredReferences = <String>{
          for (final p in controller.serviceConfig['profiles'] as List? ?? [])
            (p as Map)['credential_ref'] as String,
          for (final p
              in (controller.serviceConfig['speech'] as Map?)?['profiles']
                      as List? ??
                  [])
            for (final r in ((p as Map)['credential_refs'] as Map).values)
              r as String,
        };
        if (resolved.length != requiredReferences.length) {
          throw const FormatException('agent.credential_unavailable');
        }
        // Existing immutable-version publication and its normal save-time check.
        // Crucially, the controller's loadSecrets remains Vault-only.
        await controller.saveSettings(
          controller.serviceConfig,
          resolved,
          controller.preferences,
        );
        final persisted =
            await controller.loadSecrets?.call() ?? <String, String>{};
        final published = resolveRuntimeServiceSecrets(
          controller.serviceConfig,
          persisted,
          const {},
        );
        if (published.length < resolved.length) {
          throw const FormatException('agent.credentials_not_persisted');
        }
        return {
          'credentials_persisted': true,
          'credential_count': published.length,
          'snapshot': snapshot(),
        };
      case 'navigate':
        if (params.length != 1 || !params.containsKey('page')) {
          throw const FormatException('agent.invalid_request');
        }
        nav.selectRoot(ShellPageId.values.byName(params['page'] as String));
        return snapshot();
      case 'open_course':
        if (params.length != 1 || !params.containsKey('material_id')) {
          throw const FormatException('agent.invalid_request');
        }
        await controller.openCourse(params['material_id'] as String);
        nav.selectRoot(ShellPageId.review);
        return snapshot();
      case 'queue_get':
      case 'course':
      case 'export':
      case 'events_since':
        final key = action == 'queue_get'
            ? 'request_id'
            : action == 'events_since'
            ? 'seq'
            : 'material_id';
        if (params.length != 1 || !params.containsKey(key)) {
          throw const FormatException('agent.invalid_request');
        }
        return controller.api.query({action: params});
      default:
        throw const FormatException('agent.unsupported_action');
    }
  }

  bool get _hasUnsettledJob => controller.processingJobs.any(
    (j) => !{'completed', 'cancelled'}.contains(j['state']),
  );

  Future<void> close() async {
    _timer?.cancel();
    _timer = null;
    controller.removeListener(_observe);
    await _observations;
  }
}
