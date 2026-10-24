/// Development-only cancellation/crash scenarios over the same real GUI target.
part of 'windows_gpu_offline_import_validation.dart';

const _recoveryPhases = {
  'cancel-first',
  'cancel-reopen',
  'crash-first',
  'crash-resume',
};

bool _isRecoveryPhase(String phase) => _recoveryPhases.contains(phase);
bool _isInitialRecoveryPhase(String phase) =>
    phase == 'cancel-first' || phase == 'crash-first';
bool _isNewImportPhase(String phase) =>
    phase == 'first' || _isInitialRecoveryPhase(phase);
String _recoveryFirst(String phase) =>
    phase.startsWith('cancel-') ? 'cancel-first' : 'crash-first';

/// Filesystem preflight only. A crash keeps its WAL for SQLite recovery; a
/// graceful cancel still requires a closed/checkpointed private database.
Future<Directory> gpuOfflineRecoveryRoot(String value, String phase) async {
  if (value.isEmpty || !_isRecoveryPhase(phase)) {
    throw ArgumentError('Explicit private recovery root and phase required');
  }
  final root = Directory(await Directory(value).resolveSymbolicLinks());
  final repo = root.parent.parent;
  _check(
    _path(root.parent.path).split('/').last == 'target' &&
        _path(root.path)
            .split('/')
            .last
            .startsWith('windows-gpu-offline-recovery-') &&
        await File('${repo.path}/Cargo.toml').exists() &&
        await File('${repo.path}/apps/linewise_app/pubspec.yaml').exists(),
    'Use target/windows-gpu-offline-recovery-* for recovery scenarios',
  );
  if (_isInitialRecoveryPhase(phase)) {
    _check(
      await root.list().isEmpty,
      'Recovery first stage requires an empty root',
    );
    return root;
  }
  final proof =
      jsonDecode(await File('${root.path}/proof.json').readAsString()) as Map;
  final first = proof[_recoveryFirst(phase)] as Map? ?? {};
  _check(
    _path(proof['root'] as String? ?? '') == _path(root.path) &&
        first['phase'] == _recoveryFirst(phase) &&
        first['pid'] is int &&
        first['pid'] != pid &&
        (first['job_id'] as String? ?? '').isNotEmpty &&
        first['ready'] == true &&
        proof[phase] == null,
    'Recovery must reopen its original private job in another process',
  );
  final database = File('${root.path}/linewise.sqlite');
  final wal = File('${database.path}-wal');
  if (phase == 'cancel-reopen') {
    _check(
      first['status'] == 'passed' &&
          first['native_close_completed'] == true &&
          first['app_exit_response'] == 'exit' &&
          (first['jobs_after'] as List?)?.single['state'] == 'cancelled',
      'Cancel reopen requires the original settled and normally closed task',
    );
    _check(
      !await wal.exists() || await wal.length() == 0,
      'Cancelled workspace must close/checkpoint before reopening',
    );
    _check(await _schemaVersion(database) == 20, 'Private schema20 required');
  } else {
    final control = first['control'] as Map? ?? {};
    _check(
      first['status'] == 'awaiting_external_kill' &&
          first['ready_for_external_kill'] == true &&
          first['native_close_completed'] != true &&
          first['app_exit_response'] == null &&
          control['action'] == 'crash' &&
          control['request_id'] == first['job_id'] &&
          (control['evidence'] as Map?)?['user_version'] == 20,
      'Crash resume requires the armed original process and readonly schema20 evidence',
    );
    final version = await _schemaVersion(database);
    // A new WAL-mode database may not checkpoint its user_version into page 1
    // before the crash. The external SQLite snapshot above saw actual schema20.
    _check(
      version == 20 ||
          (version == 0 && await wal.exists() && await wal.length() > 0),
      'Unexpected private database header',
    );
  }
  await _validateOfflineReopen(root);
  final source = File(
    await File(first['selected_source_path'] as String).resolveSymbolicLinks(),
  );
  _check(
    _path(source.path).startsWith('${_path(root.path)}/imports/'),
    'Recovery source must remain inside the original private imports directory',
  );
  return root;
}

/// The runner supplies and verifies the actual SQLite snapshot. This parser
/// binds only the action/job/process receiving it; it does not invent a cursor.
Map<String, dynamic> gpuOfflineRecoveryControl(
  Map value,
  String phase,
  String requestId,
) {
  final action = phase == 'cancel-first' ? 'cancel' : 'crash';
  _check(
    _isInitialRecoveryPhase(phase) &&
        value['action'] == action &&
        value['request_id'] == requestId &&
        value['evidence'] is Map &&
        (value['evidence'] as Map).isNotEmpty,
    'Control must bind this phase and original request with readonly evidence',
  );
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);
}

void _recoveryObservation(Map<String, dynamic> report, dynamic response) {
  final jobs = response is Map && response['jobs'] is List
      ? response['jobs'] as List
      : response is Map &&
            response['request_id'] != null &&
            response['state'] != null
      ? [response]
      : const [];
  final transitions = report['job_transitions'] as List;
  for (final job in jobs) {
    if (report['job_id'] != null && job['request_id'] != report['job_id']) {
      continue;
    }
    final copy = jsonDecode(jsonEncode(job));
    if (transitions.isEmpty ||
        jsonEncode(transitions.last) != jsonEncode(copy)) {
      transitions.add(copy);
    }
  }
}

Future<dynamic> Function(Map<String, dynamic>) _recoveryReadCommand(
  String phase,
  Map<String, dynamic> report,
  void Function() save,
) {
  // Retain production exception mapping and transport, observing its public
  // injectable read boundary; this unused façade never opens another session.
  final read = NativeWorkspaceApi(platformIsAndroid: false).readCommand;
  if (!_isRecoveryPhase(phase)) return read;
  return (command) async {
    final audit = report.putIfAbsent('queries', () => <dynamic>[]) as List;
    final entry = <String, dynamic>{
      'at_utc': DateTime.now().toUtc().toIso8601String(),
      'command': jsonDecode(jsonEncode(command)),
    };
    audit.add(entry);
    save();
    try {
      for (final action in ['cancel', 'resume']) {
        final value = command['queue_$action'];
        if (value == null) continue;
        _check(
          phase == (action == 'cancel' ? 'cancel-first' : 'crash-resume') &&
              value is Map &&
              value['request_id'] == report['job_id'] &&
              audit
                      .where(
                        (item) => (item['command'] as Map).containsKey(
                          'queue_$action',
                        ),
                      )
                      .length ==
                  1,
          'Only one real $action of the original job is permitted',
        );
      }
      _check(
        !command.containsKey('queue_submit') || _isInitialRecoveryPhase(phase),
        'Reopen cannot submit any new task',
      );
      final result = await read(command);
      entry['response'] = jsonDecode(jsonEncode(result));
      _recoveryObservation(report, result);
      save();
      return result;
    } catch (error) {
      entry['error'] = error.toString();
      save();
      rethrow;
    }
  };
}

Future<Map<String, dynamic>> _fileIdentity(File file) async => {
  'path': file.path,
  'bytes': await file.length(),
  'sha256': await _sha(file),
};

Future<void> _captureRecoverySelection(
  Directory root,
  Map<String, File> inputs,
  Map<String, dynamic> report,
) async {
  final selected = await Directory('${root.path}/imports')
      .list()
      .where((entry) => entry is File)
      .cast<File>()
      .toList();
  _check(
    selected.length == 1,
    'Exactly one real private audio selection required',
  );
  final source = await _fileIdentity(selected.single);
  _check(
    source['sha256'] == (report['inputs'] as Map)['audio']['sha256'],
    'The actual GUI source copy changed bytes',
  );
  report['selected_source'] = source;
  report['selected_source_path'] = selected.single.path;
  _check(inputs['audio'] != null, 'Explicit original audio missing');
}

Map<String, dynamic> _onlyRecoveryJob(
  WorkspaceController controller,
  String id,
  Map<String, dynamic> report,
) {
  _check(
    controller.processingJobs.length == 1 &&
        controller.processingJobs.single['request_id'] == id,
    'Only the original recovery task may exist',
  );
  final job = Map<String, dynamic>.from(controller.processingJobs.single);
  _recoveryObservation(report, {
    'jobs': [job],
  });
  return job;
}

Future<Map<String, dynamic>> _waitRecoveryControl({
  required String phase,
  required Directory root,
  required String id,
  required WorkspaceController controller,
  required Map<String, dynamic> report,
  required void Function() save,
}) async {
  report['waiting_for_control'] = true;
  save();
  final file = File('${root.path}/control.json');
  final timer = Stopwatch()..start();
  while (timer.elapsed.inSeconds < 300) {
    await controller.refreshProcessing();
    final job = _onlyRecoveryJob(controller, id, report);
    _check(
      const ['queued', 'active', 'restoring'].contains(job['state']) &&
          (job['stage'] == null || job['stage'] == 'asr'),
      'Missed the real active-ASR control window: $job',
    );
    if (await file.exists()) {
      Map? value;
      try {
        value = jsonDecode(await file.readAsString()) as Map;
      } on FormatException {
        // A runner may still be writing. No action occurs until complete JSON.
      }
      if (value != null) {
        _check(
          const ['active', 'restoring'].contains(job['state']) &&
              job['stage'] == 'asr',
          'Control arrived outside active ASR',
        );
        final control = gpuOfflineRecoveryControl(value, phase, id);
        report['control'] = control;
        report['control_received_by_pid'] = pid;
        report['job_at_control'] = job;
        report['waiting_for_control'] = false;
        save();
        return control;
      }
    }
    save();
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  throw StateError('No matching readonly runner control received');
}

Future<List<Map<String, dynamic>>> _publishedAsrManifests(
  Directory root,
) async {
  final result = <Map<String, dynamic>>[];
  final speech = Directory('${root.path}/speech');
  if (!await speech.exists()) return result;
  await for (final file in speech.list(recursive: true, followLinks: false)) {
    if (file is! File || !file.path.endsWith('.json')) continue;
    dynamic value;
    try {
      value = jsonDecode(await file.readAsString());
    } on FormatException {
      continue;
    }
    if (value is Map && value['format'] == 'linewise-asr-chunks-v1') {
      result.add({'file': await _fileIdentity(file), 'response': value});
    }
  }
  return result;
}

/// Validate the real admission without treating Windows separator spelling as
/// a different selected file. This never rewrites the retained request payload.
Future<void> gpuOfflineRecoveryAdmission(
  List<Map<String, dynamic>> admissions,
  String requestId,
  String selectedSourcePath,
) async {
  _check(
    admissions.length == 1,
    'Recovery requires one ordinary GUI admission',
  );
  final admission = admissions.single;
  final payload = admission['payload'];
  _check(
    requestId.isNotEmpty &&
        admission['id'] == requestId &&
        admission['route'] == 'queue_audio' &&
        payload is Map &&
        payload['source_path'] is String &&
        (payload['source_path'] as String).isNotEmpty &&
        selectedSourcePath.isNotEmpty,
    'Recovery must retain the original ordinary GUI admission',
  );
  final admitted = File((payload as Map)['source_path'] as String);
  final selected = File(selectedSourcePath);
  _check(
    await admitted.exists() && await selected.exists(),
    'Recovery admission must reference the selected existing source',
  );
  _check(
    _path(await admitted.resolveSymbolicLinks()) ==
        _path(await selected.resolveSymbolicLinks()),
    'Recovery admission must reference the same selected source file',
  );
}

Future<void> _runRecoveryScenario({
  required String phase,
  required Directory root,
  required String id,
  required Map<String, dynamic> proof,
  required Map<String, dynamic> report,
  required WorkspaceController controller,
  required _ProofApi api,
  required ShellNav nav,
  required GlobalKey capture,
  required void Function() save,
}) async {
  report['validation_scope'] = 'GPU chunk cancellation/resume protocol only';
  report['full_course_acceptance_claimed'] = false;
  report['sqlite_prefix_verification'] = 'external readonly runner';
  report['inference_requested'] = phase != 'cancel-reopen';
  report['transition_evidence'] =
      'actual query replies and controller projections';
  nav.selectRoot(ShellPageId.progress);
  await frame();
  if (_isInitialRecoveryPhase(phase)) {
    await gpuOfflineRecoveryAdmission(
      api.imports,
      id,
      report['selected_source_path'] as String,
    );
    await _waitRecoveryControl(
      phase: phase,
      root: root,
      id: id,
      controller: controller,
      report: report,
      save: save,
    );
    if (phase == 'crash-first') {
      report['ready_for_external_kill'] = true;
      report['status'] = 'awaiting_external_kill';
      report['normal_close_requested'] = false;
      save();
      debugPrint('LINEWISE_GPU_RECOVERY|ready_for_external_kill|$id|$pid');
      // External process-tree termination is the experiment. Never substitute
      // controller.close, cancellation, exit(), a fake provider or model output.
      while (true) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await controller.refreshProcessing();
        final job = _onlyRecoveryJob(controller, id, report);
        _check(
          const ['active', 'restoring'].contains(job['state']) &&
              job['stage'] == 'asr',
          'External kill did not occur during active ASR',
        );
        save();
      }
    }
    await _press(capture, ValueKey('cancel-job-$id'));
  } else {
    final first = proof[_recoveryFirst(phase)] as Map;
    report['original_control'] = first['control'];
    _check(
      await _sha(File(controller.localWhisperModelPath)) ==
          (first['inputs'] as Map)['model']['sha256'],
      'Reopen changed the actual GUI-imported model copy',
    );
    report['selected_source'] = first['selected_source'];
    report['selected_source_path'] = first['selected_source_path'];
    _check(
      api.imports.isEmpty &&
          controller.lastSubmittedJobId == null &&
          controller.windowsGpuOfflineSelected,
      'Reopen must retain GPU settings without a new import',
    );
    _check(
      jsonEncode(
            await _fileIdentity(File(report['selected_source_path'] as String)),
          ) ==
          jsonEncode(first['selected_source']),
      'Reopen changed the original audio copy',
    );
    await controller.refreshProcessing();
    final original = _onlyRecoveryJob(controller, id, report);
    if (phase == 'cancel-reopen') {
      _check(
        original['state'] == 'cancelled' &&
            !(original['allowed_actions'] as List).contains('resume'),
        'Cancelled task must remain terminal without Resume',
      );
    } else {
      _check(
        original['state'] == 'interrupted' &&
            original['cancel_requested'] == false,
        'Killed original task must reopen Interrupted before any Resume',
      );
      report['interrupted_before_resume'] = original;
      save();
      final readiness = Stopwatch()..start();
      while (!(_onlyRecoveryJob(controller, id, report)['allowed_actions']
                  as List)
              .contains('resume') &&
          readiness.elapsed.inSeconds < 20) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await controller.refreshProcessing();
      }
      _check(
        (_onlyRecoveryJob(controller, id, report)['allowed_actions'] as List)
            .contains('resume'),
        'Native death reconciliation did not permit Resume',
      );
      await _press(capture, ValueKey('resume-job-$id'));
      await _until(
        () => (report['queries'] as List).any(
          (entry) =>
              (entry['command'] as Map).containsKey('queue_resume') &&
              entry.containsKey('response'),
        ),
        'Actual Resume query did not complete',
      );
    }
  }
  final waiting = Stopwatch()..start();
  Map<String, dynamic> job;
  do {
    await controller.refreshProcessing();
    job = _onlyRecoveryJob(controller, id, report);
    save();
    if (phase.startsWith('cancel-') && job['state'] == 'cancelled') break;
    if (phase == 'crash-resume' &&
        const [
          'completed',
          'needs_manual',
          'awaiting_retry',
          'interrupted',
          'cancelled',
        ].contains(job['state'])) {
      if (job['state'] == 'interrupted' &&
          controller.queueActionsInFlight.contains(id)) {
        // The actual button callback has not published its query yet.
      } else {
        break;
      }
    }
    await Future<void>.delayed(const Duration(milliseconds: 100));
  } while (waiting.elapsed.inSeconds < 300);
  await controller.refresh();
  report['jobs_after'] = List.of(controller.processingJobs);
  report['course_count_after'] = controller.library.length;
  report['inference_requested'] = phase != 'cancel-reopen';
  report['new_import_count'] = api.imports.length;
  if (phase.startsWith('cancel-')) {
    _check(
      job['state'] == 'cancelled' &&
          !(job['allowed_actions'] as List).contains('resume') &&
          _mountedElement(
                capture,
                (widget) => widget.key == ValueKey('resume-job-$id'),
              ) ==
              null,
      'Cancelled state must not expose a Resume button',
    );
    report['cancellation_settled'] = true;
    report['resume_exposed'] = false;
  } else {
    final manifests = await _publishedAsrManifests(root);
    report['published_asr_manifests'] = manifests;
    _check(
      manifests.isNotEmpty &&
          (job['state'] == 'completed' ||
              (job['state'] == 'needs_manual' && job['stage'] != 'asr')),
      'Resumed ASR did not publish its complete manifest: $job',
    );
    report['asr_manifest_published'] = true;
    report['asr_protocol_result'] =
        'published; verify SQLite prefix/chain with runner';
    report['course_completed'] = job['state'] == 'completed';
    report['course_failure'] = job['failure'];
    report['course_stage'] = job['stage'];
  }
  _check((report['errors'] as List).isEmpty, 'Flutter/player reported errors');
  report['events'] = List.of(controller.events);
  save();
}

void _retainedRecoveryChunks(Map<String, dynamic> report) {
  final before = report['speech_files_before'] as List;
  final after = report['speech_files_after'] as List;
  final oldFinals = before.where(
    (file) =>
        RegExp(r'/chunk-\d{6}\.json$').hasMatch(_path(file['path'] as String)),
  );
  for (final old in oldFinals) {
    final same = after.where((file) => file['path'] == old['path']).toList();
    _check(
      same.length == 1 &&
          same.single['sha256'] == old['sha256'] &&
          same.single['bytes'] == old['bytes'],
      'Resume altered an already published original chunk file',
    );
  }
  report['old_published_chunk_files_unchanged'] = oldFinals.length;
}
