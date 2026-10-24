/// Development-only long natural GPU work with real cached-course playback.
/// Resource observations belong to the outer process-bound runner.
part of 'windows_gpu_offline_import_validation.dart';

bool _isLongPhase(String phase) => const [
  'long-complete',
  'long-cancel',
  'long-resume',
  'long-close',
  'long-close-reopen',
].contains(phase);
bool _isInitialLongPhase(String phase) =>
    const ['long-complete', 'long-cancel', 'long-close'].contains(phase);
bool _isLongClosePhase(String phase) =>
    phase == 'long-close' || phase == 'long-close-reopen';
String? _priorLongPhase(String phase) => switch (phase) {
  'long-resume' => 'long-complete',
  'long-close-reopen' => 'long-close',
  _ => null,
};

/// Read-only staging check. This entry never opens the original seed database.
Future<Directory> gpuOfflineLongRoot(String value, String phase) async {
  if (value.isEmpty || !_isLongPhase(phase)) {
    throw ArgumentError(
      'Explicit long natural-input phase and private root required',
    );
  }
  final root = Directory(await Directory(value).resolveSymbolicLinks());
  final target = root.parent;
  _check(
    _path(target.path).split('/').last == 'target' &&
        _path(root.path)
            .split('/')
            .last
            .startsWith('windows-gpu-offline-long-') &&
        await File('${target.parent.path}/Cargo.toml').exists() &&
        await File('${target.parent.path}/apps/linewise_app/pubspec.yaml')
            .exists(),
    'Use target/windows-gpu-offline-long-*',
  );
  final resume = phase == 'long-resume';
  final closeReopen = phase == 'long-close-reopen';
  final proofFile = File('${root.path}/proof.json');
  if (resume) {
    final prior = jsonDecode(await proofFile.readAsString()) as Map;
    final original = prior['long-complete'] as Map? ?? {};
    final resumeInput = jsonDecode(
      await File('${root.path}/long-resume-input.json').readAsString(),
    ) as Map;
    _check(
      _path(prior['root'] as String? ?? '') == _path(root.path) &&
          original['phase'] == 'long-complete' &&
          original['pid'] is int &&
          original['pid'] != pid &&
          original['job_id'] == resumeInput['request_id'] &&
          prior['long-resume'] == null &&
          await _sha(proofFile) == resumeInput['prior_proof_sha256'],
      'Resume must retain the exact prior report and original long request',
    );
    gpuOfflineLongResumePrefix(resumeInput, original['job_id'] as String);
  } else if (closeReopen) {
    final prior = jsonDecode(await proofFile.readAsString()) as Map;
    final first = prior['long-close'] as Map? ?? {};
    final reopenInput = jsonDecode(
      await File('${root.path}/long-close-reopen-input.json').readAsString(),
    ) as Map;
    _check(
      _path(prior['root'] as String? ?? '') == _path(root.path) &&
          prior['long-close-reopen'] == null,
      'Keep the original close proof unchanged',
    );
    gpuOfflineLongCloseReopenEvidence(
      reopenInput,
      first,
      await _sha(proofFile),
      await _sha(File('${root.path}/long-close-armed.json')),
      Platform.resolvedExecutable,
      pid,
    );
    _check(
      jsonEncode(await gpuOfflineLongOutboxFiles(root)) ==
          jsonEncode(reopenInput['outbox_files']),
      'Closed outbox changed before cold reopen',
    );
  } else {
    _check(!await proofFile.exists(), 'Use a fresh long-run report root');
  }
  final seed =
      jsonDecode(await File('${root.path}/seed.json').readAsString()) as Map;
  final source = Directory(
    await Directory(seed['source_root'] as String).resolveSymbolicLinks(),
  );
  _check(
    _path(source.parent.path) == _path(target.path) &&
        _path(source.path)
            .split('/')
            .last
            .startsWith('windows-gpu-offline-import-'),
    'Seed must be a closed private GPU import proof in the same checkout',
  );
  final original =
      jsonDecode(await File('${source.path}/proof.json').readAsString()) as Map;
  final first = original['first'] as Map? ?? {};
  _check(
    _path(original['root'] as String? ?? '') == _path(source.path) &&
        first['status'] == 'passed' &&
        first['native_close_completed'] == true &&
        first['app_exit_response'] == 'exit' &&
        first['pid'] is int &&
        first['pid'] != pid &&
        seed['material_id'] == first['material_id'] &&
        (seed['material_id'] as String? ?? '').isNotEmpty,
    'Retain the exact completed course from the closed seed proof',
  );
  for (final directory in [source, root]) {
    final database = File('${directory.path}/linewise.sqlite');
    final wal = File('${database.path}-wal');
    _check(
      (resume && directory.path == root.path) ||
          !await wal.exists() ||
          await wal.length() == 0,
      'Close/checkpoint private seed and fresh copy; retain resume WAL',
    );
    _check(
      await _schemaVersion(database) == 20,
      'Private schema20 seed and copy required',
    );
  }
  _check(
    await _sha(File('${source.path}/linewise.sqlite')) ==
            seed['source_database_sha256'] &&
        (resume ||
            closeReopen ||
            await _sha(File('${root.path}/linewise.sqlite')) ==
                seed['source_database_sha256']) &&
        await _sha(File('${source.path}/proof.json')) ==
            seed['source_proof_sha256'],
    'Runner must stage an exact closed private snapshot before the App opens it',
  );
  _check(
    await File('${root.path}/long-input.json').exists(),
    'Explicit natural-input metadata required',
  );
  await _validateOfflineReopen(root);
  return root;
}

/// Bind an original natural MP4/WAV to the actual selected source. Decode is
/// performed by the production queue; this tool never pre-decodes a substitute.
Map<String, dynamic> gpuOfflineLongInput(
  Map value,
  String sourcePath,
  String sourceSha,
) {
  final source = value['source'] as Map? ?? {};
  final sha = RegExp(r'^[a-f0-9]{64}$');
  _check(
    value['schema_version'] == 1 &&
        value['kind'] == 'natural_speech' &&
        _path(source['path'] as String? ?? '') == _path(sourcePath) &&
        source['sha256'] == sourceSha &&
        sha.hasMatch(sourceSha) &&
        source['bytes'] is int &&
        (source['bytes'] as int) > 0 &&
        source['duration_ms'] is int &&
        (source['duration_ms'] as int) > 0 &&
        (source['duration_ms'] as int) <= 14400000,
    'Bind declared natural source and measured duration to the actual selected file',
  );
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);
}

/// Control carries the original observer JSON strings unchanged. Receipt/chain
/// verification and live process-incarnation checks remain the runner's job.
Map<String, dynamic> gpuOfflineLongControl(
  Map value,
  String phase,
  String requestId,
  int guiPid,
) {
  final expectedAction = switch (phase) {
    'long-cancel' => 'cancel',
    'long-close' => 'close',
    _ => 'verify_complete',
  };
  final evidence = value['evidence'] as Map? ?? {};
  final plans = (evidence['plans'] as List? ?? [])
      .whereType<Map>()
      .where((plan) => plan['request_id'] == requestId)
      .toList();
  _check(
    _isLongPhase(phase) &&
        phase != 'long-close-reopen' &&
        value['schema_version'] == 1 &&
        value['action'] == expectedAction &&
        value['request_id'] == requestId &&
        value['gui_pid'] == guiPid &&
        evidence['user_version'] == 20 &&
        evidence['prefix_observed_for'] == requestId &&
        plans.length == 1,
    'Control must bind this phase, GUI incarnation and original observed job',
  );
  final observed = plans.single;
  final plan = observed['plan'] as Map? ?? {};
  _check(
    plan['request_id'] == requestId &&
        plan['sample_rate'] == 16000 &&
        plan['channels'] == 1 &&
        plan['total_frames'] is int &&
        (plan['total_frames'] as int) > 0 &&
        RegExp(r'^[a-f0-9]{64}$')
            .hasMatch(plan['source_pcm_hash'] as String? ?? '') &&
        observed['next_index'] is int &&
        observed['next_frame'] is int,
    'Observed ASR plan must retain the new job and its positive mono16k PCM identity',
  );
  final decoded = evidence['decoded_pcm'];
  _check(
    decoded == null || decoded is Map,
    'Decoded PCM metadata must be an explicit observer object',
  );
  if (decoded is Map) {
    _check(
      decoded['request_id'] == requestId &&
          decoded['sha256'] == plan['source_pcm_hash'] &&
          decoded['frames'] == plan['total_frames'] &&
          decoded['sample_rate_hz'] == plan['sample_rate'] &&
          decoded['channels'] == plan['channels'] &&
          decoded['bits_per_sample'] == 16,
      'Observed production Decode PCM and ASR plan disagree',
    );
  }
  if (phase == 'long-cancel' || phase == 'long-close') {
    _check(
      (observed['next_index'] as int) >= (phase == 'long-close' ? 4 : 1) &&
          (observed['next_frame'] as int) > 0 &&
          (observed['next_frame'] as int) < (plan['total_frames'] as int) &&
          observed['manifest'] == null,
      'Stopping observation needs an actual saved prefix with remaining inference',
    );
  } else {
    _check(
      observed['next_frame'] == plan['total_frames'] &&
          observed['manifest'] is Map &&
          RegExp(r'^[a-f0-9]{64}$')
              .hasMatch(observed['manifest_hash'] as String? ?? ''),
      'Complete requires all ASR frames and a published manifest, not just a long input',
    );
  }
  if (phase == 'long-close') {
    final jobs = (evidence['jobs'] as List? ?? [])
        .whereType<Map>()
        .where((job) => job['request_id'] == requestId)
        .toList();
    _check(
      decoded is Map &&
          jobs.length == 1 &&
          jobs.single['state'] == 'active' &&
          jobs.single['stage'] == 'asr' &&
          const [false, 0].contains(jobs.single['cancel_requested']),
      'Close observation needs actual active ASR, verified PCM and no user cancellation',
    );
  }
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);
}

/// Diagnostic only: match an actually entered, unsettled transport call with
/// the immutable intent already published by the production RequestOutbox.
List<Map<String, dynamic>> gpuOfflineLongPendingPlayback(
  List writes,
  List<PendingWrite> pending,
  String materialId,
  DateTime activeSince,
) {
  final result = <Map<String, dynamic>>[];
  for (final entry in writes.whereType<Map>()) {
    final request = entry['request'];
    if (request is! Map ||
        request['route'] != 'save_playback' ||
        entry.containsKey('settled_at_utc') ||
        (request['payload'] as Map?)?['material_id'] != materialId) {
      continue;
    }
    final entered = DateTime.tryParse(entry['at_utc'] as String? ?? '');
    if (entered == null || entered.isBefore(activeSince)) continue;
    final disk = pending.where((value) => value.id == request['id']).toList();
    _check(
      disk.length == 1 &&
          jsonEncode(disk.single.toJson()) == jsonEncode(request),
      'Pending playback must retain its actual saved UUID and original payload',
    );
    result.add(Map<String, dynamic>.from(jsonDecode(jsonEncode(entry)) as Map));
  }
  _check(result.isNotEmpty, 'No actual unsettled playback intent during ASR');
  return result;
}

/// Read the closed outbox as bytes; never dispatch or clean pending requests.
Future<List<Map<String, dynamic>>> gpuOfflineLongOutboxFiles(
  Directory root,
) async {
  final directory = Directory('${root.path}/outbox');
  if (!await directory.exists()) return [];
  final files = await directory
      .list(followLinks: false)
      .where((entry) => entry is File)
      .cast<File>()
      .toList();
  files.sort(
    (a, b) => a.uri.pathSegments.last.compareTo(b.uri.pathSegments.last),
  );
  return [
    for (final file in files)
      {
        'name': file.uri.pathSegments.last,
        'bytes': await file.length(),
        'sha256': await _sha(file),
      },
  ];
}

/// Read-only evidence from the external WM_CLOSE observer. This never resumes
/// the original task; receipt/chain and process-incarnation validation are external.
Map<String, dynamic> gpuOfflineLongCloseReopenEvidence(
  Map value,
  Map prior,
  String proofSha,
  String armedSha,
  String executable,
  int currentPid,
) {
  final id = prior['job_id'];
  final closed = value['closed_gui'] as Map? ?? {};
  final evidence = value['evidence'] as Map? ?? {};
  final jobs = (evidence['jobs'] as List? ?? [])
      .whereType<Map>()
      .where((job) => job['request_id'] == id)
      .toList();
  final plans = (evidence['plans'] as List? ?? [])
      .whereType<Map>()
      .where((plan) => plan['request_id'] == id)
      .toList();
  _check(
    value['schema_version'] == 1 &&
        id is String &&
        id.isNotEmpty &&
        value['request_id'] == id &&
        value['prior_proof_sha256'] == proofSha &&
        value['armed_sha256'] == armedSha &&
        RegExp(r'^[a-f0-9]{64}$').hasMatch(proofSha) &&
        RegExp(r'^[a-f0-9]{64}$').hasMatch(armedSha) &&
        prior['phase'] == 'long-close' &&
        prior['status'] == 'armed' &&
        prior['close_scenario_armed'] == true &&
        prior['native_close_completed'] == true &&
        prior['workspace_close'] == 'completed' &&
        prior['pid'] is int &&
        prior['pid'] != currentPid &&
        closed['pid'] == prior['pid'] &&
        (closed['start_token'] as String? ?? '').isNotEmpty &&
        _path(closed['path'] as String? ?? '') == _path(executable) &&
        _path(prior['gui_executable'] as String? ?? '') == _path(executable) &&
        closed['actual_exit'] == 0 &&
        closed['close_main_window_sent'] == true &&
        closed['cleanup_terminated'] == false &&
        value['bound_worker_exited'] == true &&
        value['outbox_files'] is List &&
        evidence['user_version'] == 20 &&
        evidence['prefix_observed_for'] == id &&
        jobs.length == 1 &&
        plans.length == 1 &&
        const [
          'needs_manual',
          'interrupted',
          'awaiting_retry',
        ].contains(jobs.single['state']) &&
        const [false, 0].contains(jobs.single['cancel_requested']),
    'Cold reopen requires the exact original normal WM_CLOSE proof and independently exited processes',
  );
  final plan = plans.single;
  final spec = plan['plan'] as Map? ?? {};
  _check(
    spec['request_id'] == id &&
        plan['next_index'] is int &&
        (plan['next_index'] as int) >= 4 &&
        plan['next_frame'] is int &&
        spec['total_frames'] is int &&
        (plan['next_frame'] as int) > 0 &&
        (plan['next_frame'] as int) < (spec['total_frames'] as int) &&
        plan['manifest'] == null,
    'Cold reopen must retain the unfinished original prefix, not a replacement job',
  );
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);
}

/// Only the outer observer creates this failure message. Keep its evidence
/// unchanged and let the real GUI close normally instead of racing a tree kill.
Map<String, dynamic> gpuOfflineLongControlError(
  Map value,
  String requestId,
  int guiPid,
) {
  final failure = value['failure'];
  _check(
    value['schema_version'] == 1 &&
        value['request_id'] == requestId &&
        value['gui_pid'] == guiPid &&
        value['evidence'] is Map &&
        (failure is Map || (failure is String && failure.isNotEmpty)),
    'Observer failure must bind the original request and current GUI',
  );
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(value)) as Map);
}

/// This is a captured prefix, not authority to change or regenerate a receipt.
/// The external runner also compares every original raw/receipt byte after exit.
Map<String, dynamic> gpuOfflineLongResumePrefix(Map value, String requestId) {
  final evidence = value['evidence'] as Map? ?? {};
  final plans = (evidence['plans'] as List? ?? [])
      .whereType<Map>()
      .where((p) => p['request_id'] == requestId)
      .toList();
  final jobs = (evidence['jobs'] as List? ?? [])
      .whereType<Map>()
      .where((j) => j['request_id'] == requestId)
      .toList();
  _check(
    value['schema_version'] == 1 &&
        value['request_id'] == requestId &&
        RegExp(r'^[a-f0-9]{64}$')
            .hasMatch(value['prior_proof_sha256'] as String? ?? '') &&
        evidence['user_version'] == 20 &&
        evidence['prefix_observed_for'] == requestId &&
        plans.length == 1 &&
        jobs.length == 1 &&
        const [
          'needs_manual',
          'interrupted',
          'awaiting_retry',
        ].contains(jobs.single['state']) &&
        jobs.single['cancel_requested'] != true &&
        jobs.single['cancel_requested'] != 1,
    'Resume requires an exact unfinished original job and saved prefix',
  );
  final observed = plans.single;
  final plan = observed['plan'] as Map? ?? {};
  final chunks = (observed['chunks'] as List? ?? []).whereType<Map>().toList();
  _check(
    plan['request_id'] == requestId &&
        plan['sample_rate'] == 16000 &&
        plan['channels'] == 1 &&
        observed['next_index'] is int &&
        (observed['next_index'] as int) > 0 &&
        observed['next_frame'] is int &&
        (observed['next_frame'] as int) > 0 &&
        plan['total_frames'] is int &&
        (observed['next_frame'] as int) < (plan['total_frames'] as int) &&
        observed['manifest'] == null &&
        chunks.length == observed['next_index'] &&
        List.generate(
          chunks.length,
          (i) => chunks[i]['chunk_index'] == i && chunks[i]['accepted'] == 1,
        ).every((valid) => valid),
    'Resume must preserve a complete accepted prefix with an unfinished suffix',
  );
  return Map<String, dynamic>.from(jsonDecode(jsonEncode(observed)) as Map);
}

/// A sample only succeeds on the real native clock. A legal AB transition can
/// temporarily pause the engine; the caller records it and samples again.
bool gpuOfflineLongPlaybackAdvanced(
  Map before,
  Map after,
  Map beforeView,
  Map afterView,
) {
  final a = double.tryParse(before['audio_pts'] as String? ?? '');
  final b = double.tryParse(after['audio_pts'] as String? ?? '');
  return before['pause'] == 'no' &&
      after['pause'] == 'no' &&
      a != null &&
      b != null &&
      a.isFinite &&
      b.isFinite &&
      (b > a || (b < a && beforeView['generation'] != afterView['generation']));
}

Future<dynamic> Function(Map<String, dynamic>) _longReadCommand(
  String phase,
  Map<String, dynamic> report,
  void Function() save,
) {
  final read = NativeWorkspaceApi(platformIsAndroid: false).readCommand;
  return (command) async {
    _check(
      (!command.containsKey('queue_submit') || _isInitialLongPhase(phase)) &&
          (!command.containsKey('queue_retry') || !_isLongClosePhase(phase)),
      'Cold close/reopen cannot submit or retry processing work',
    );
    for (final action in ['cancel', 'resume']) {
      final value = command['queue_$action'];
      if (value == null) continue;
      final key = '${action}_queries';
      final audit = report.putIfAbsent(key, () => <dynamic>[]) as List;
      _check(
        phase == (action == 'cancel' ? 'long-cancel' : 'long-resume') &&
            value is Map &&
            value['request_id'] == report['job_id'] &&
            audit.isEmpty,
        'Only one real $action of the original long job is permitted',
      );
      final entry = <String, dynamic>{
        'at_utc': DateTime.now().toUtc().toIso8601String(),
        'command': jsonDecode(jsonEncode(command)),
      };
      audit.add(entry);
      save();
      try {
        final result = await read(command);
        entry['response'] = jsonDecode(jsonEncode(result));
        save();
        return result;
      } catch (error) {
        entry['error'] = error.toString();
        save();
        rethrow;
      }
    }
    return read(command);
  };
}

/// Acknowledges only the observation identity; memory measurements themselves
/// remain in the outer runner's bound-process CSV, written before this ACK.
bool gpuOfflineLongResourceAck(Map value, int guiPid, String signal) =>
    const [
      'post_cancel_0s',
      'post_cancel_5s',
      'post_cancel_15s',
      'post_cancel_30s',
    ].contains(signal) &&
    value['schema_version'] == 1 &&
    value['gui_pid'] == guiPid &&
    value['signal'] == signal;

Future<Map<String, dynamic>> _waitLongResourceAck(
  Directory root,
  String signal,
) async {
  final file = File('${root.path}/resource-observed.json');
  final clock = Stopwatch()..start();
  while (clock.elapsed.inSeconds < 20) {
    if (await file.exists()) {
      Map? value;
      try {
        value = jsonDecode(await file.readAsString()) as Map;
      } on FormatException {
        /* Wait for complete atomic ACK. */
      }
      if (value != null && gpuOfflineLongResourceAck(value, pid, signal)) {
        return {
          'identity': Map<String, dynamic>.from(value),
          'waited_ms': clock.elapsedMilliseconds,
        };
      }
    }
    await Future<void>.delayed(const Duration(milliseconds: 50));
  }
  throw StateError(
    'Outer resource measurement ACK missing for $signal; this checkpoint is not measured',
  );
}

void _longJsonl(Directory root, String name, Map value) {
  File('${root.path}/$name')
      .writeAsStringSync('${jsonEncode(value)}\n', mode: FileMode.append);
}

Future<void> _runLongScenario({
  required String phase,
  required Directory root,
  required Map<String, File> files,
  required WorkspaceController controller,
  required MediaKitDevice player,
  required _ProofApi api,
  required ShellNav nav,
  required GlobalKey capture,
  required Map<String, dynamic> report,
  required void Function() save,
}) async {
  final seed =
      jsonDecode(await File('${root.path}/seed.json').readAsString()) as Map;
  final seedRoot = Directory(seed['source_root'] as String);
  final seedDb = File('${seedRoot.path}/linewise.sqlite');
  final originalProofFile = File('${seedRoot.path}/proof.json');
  final originalProof =
      jsonDecode(await originalProofFile.readAsString()) as Map;
  final first = originalProof['first'] as Map;
  final originalDbSha = await _sha(seedDb);
  final originalProofSha = await _sha(originalProofFile);
  _check(
    seed['source_database_sha256'] == originalDbSha &&
        seed['source_proof_sha256'] == originalProofSha,
    'Runner must stage an exact, closed private database snapshot',
  );
  final input = gpuOfflineLongInput(
    jsonDecode(await File('${root.path}/long-input.json').readAsString())
        as Map,
    files['audio']!.path,
    (report['inputs'] as Map)['audio']['sha256'] as String,
  );
  final naturalSource = File((input['source'] as Map)['path'] as String);
  _check(
    await naturalSource.length() == input['source']['bytes'] &&
        await _sha(naturalSource) == input['source']['sha256'],
    'Natural source changed',
  );
  _check(
    (report['inputs'] as Map)['audio']['sha256'] !=
            first['inputs']['audio']['sha256'] &&
        (report['inputs'] as Map)['model']['sha256'] ==
            first['inputs']['model']['sha256'] &&
        await _sha(File(controller.localWhisperModelPath)) ==
            first['inputs']['model']['sha256'],
    'Use distinct long audio and the unchanged private GPU model',
  );
  report['validation_scope'] = 'long natural GPU ASR, cached-course playback overlap, and resource-observation protocol only';
  report['four_hour_acceptance'] = false;
  report['long_input'] = input;
  report['seed'] = seed;
  report['resource_release_measured_by'] = 'outer process-bound runner; GUI signals are observation times, not memory measurements';
  final clock = Stopwatch()..start();
  void signal(String name, {Map<String, dynamic> facts = const {}}) {
    final event = <String, dynamic>{
      'schema_version': 1,
      'phase': phase,
      'signal': name,
      'gui_pid': pid,
      'request_id': report['job_id'],
      'at_utc': DateTime.now().toUtc().toIso8601String(),
      'elapsed_ms': clock.elapsedMilliseconds,
      ...facts,
    };
    report['last_signal'] = event;
    (report.putIfAbsent('signals', () => <dynamic>[]) as List).add(event);
    _longJsonl(root, 'long-signals.jsonl', event);
    final target = File('${root.path}/long-phase.json');
    final part = File('${target.path}.part');
    part.writeAsStringSync(jsonEncode(event), flush: true);
    part.renameSync(target.path);
    save();
  }

  Map<String, dynamic> playbackView() => {
    for (final key in [
      'material_id',
      'generation',
      'sentence_id',
      'position_ms',
      'playing',
      'mode',
      'rate',
      'loop_active',
    ])
      key: controller.playback?[key],
  };
  Future<Map<String, dynamic>> job() async {
    final result = Map<String, dynamic>.from(
      await api.query({
        'queue_get': {'request_id': report['job_id']},
      }) as Map,
    );
    final projected = {
      for (final key in [
        'request_id',
        'state',
        'stage',
        'revision',
        'generation',
        'failure',
      ])
        key: result[key],
    };
    if (jsonEncode(report['last_job']) != jsonEncode(projected)) {
      report['last_job'] = projected;
      _longJsonl(root, 'long-jobs.jsonl', projected);
      save();
    }
    return result;
  }

  Future<Map<String, dynamic>> properties() async => {
    'audio_pts': await player.readPlaybackProperty('audio-pts'),
    'pause': await player.readPlaybackProperty('pause'),
    'speed': await player.readPlaybackProperty('speed'),
  };
  Future<void> playbackSample(Map observed) async {
    final sampling = Stopwatch()..start();
    var attempt = 0;
    while (true) {
      final before = await properties();
      final beforeView = playbackView();
      await Future<void>.delayed(const Duration(milliseconds: 400));
      final after = await properties();
      final afterView = playbackView();
      final advanced = gpuOfflineLongPlaybackAdvanced(
        before,
        after,
        beforeView,
        afterView,
      );
      _longJsonl(root, 'long-playback.jsonl', {
        'at_utc': DateTime.now().toUtc().toIso8601String(),
        'job_state': observed['state'],
        'job_stage': observed['stage'],
        'attempt': ++attempt,
        'sample_elapsed_ms': sampling.elapsedMilliseconds,
        'native_advanced': advanced,
        'native_before': before,
        'native_after': after,
        'shared_before': beforeView,
        'shared_after': afterView,
      });
      if (advanced) break;
      _check(
        sampling.elapsed.inSeconds < 5,
        'Actual cached native playback did not recover and advance during long work',
      );
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    report['playback_samples'] = (report['playback_samples'] as int? ?? 0) + 1;
    if (observed['state'] == 'active' && observed['stage'] == 'asr') {
      report['active_asr_playback_samples'] =
          (report['active_asr_playback_samples'] as int? ?? 0) + 1;
    }
  }

  final resume = phase == 'long-resume';
  final closeReopen = phase == 'long-close-reopen';
  final resumeInput = resume
      ? jsonDecode(
          await File('${root.path}/long-resume-input.json').readAsString(),
        ) as Map
      : null;
  if (resumeInput != null) {
    report['prefix_before'] = gpuOfflineLongResumePrefix(
      resumeInput,
      report['job_id'] as String,
    );
    report['prior_proof_sha256'] = resumeInput['prior_proof_sha256'];
    save();
  }
  _check(
    controller.library.length == 1 &&
        controller.library.single['material_id'] == seed['material_id'] &&
        controller.processingJobs.every(
          (j) =>
              const ['completed', 'cancelled'].contains(j['state']) ||
              ((resume || closeReopen) &&
                  j['request_id'] == report['job_id'] &&
                  const [
                    'needs_manual',
                    'interrupted',
                    'awaiting_retry',
                  ].contains(j['state'])),
        ),
    'Seed must contain only its actual completed course and terminal tasks',
  );
  if (closeReopen) {
    final current = await job();
    _check(
      const [
            'needs_manual',
            'interrupted',
            'awaiting_retry',
          ].contains(current['state']) &&
          current['cancel_requested'] == false,
      'Cold close task must await explicit user continuation',
    );
    final reopenInput = jsonDecode(
      await File('${root.path}/long-close-reopen-input.json').readAsString(),
    ) as Map;
    report['close_reopen_input'] = reopenInput;
    report['outbox_files_before_playback'] = await gpuOfflineLongOutboxFiles(
      root,
    );
    _check(
      jsonEncode(report['outbox_files_before_playback']) ==
          jsonEncode(reopenInput['outbox_files']),
      'Startup must not retry or clean saved playback intents',
    );
    report['job_before_reopen_playback'] = current;
    save();
  }
  await controller.openCourse(seed['material_id'] as String);
  _check(
    !controller.readingOnly && controller.sentences.length == 3,
    'Retain the real three-sentence seed course',
  );
  await controller.playbackIntent({'snapshot': <String, dynamic>{}});
  final currentSentence = controller.sentences.singleWhere(
    (sentence) =>
        sentence['sentence_id'] == controller.playback?['sentence_id'],
  );
  await controller.playbackIntent({
    'mode': {'mode': 'continuous'},
  });
  await controller.playbackIntent({
    'loop': {
      'start_ms': currentSentence['start_ms'],
      'end_ms': currentSentence['end_ms'],
    },
  });
  final material = controller.materialId;
  signal(
    'baseline',
    facts: {'cached_material_id': material, 'playback': playbackView()},
  );
  await Future<void>.delayed(const Duration(seconds: 5));
  if (closeReopen) {
    nav.selectRoot(ShellPageId.study);
    await frame();
    await _press(capture, const ValueKey('play-pause'));
    await _until(
      () => controller.playback?['playing'] == true,
      'Cold cached course did not play',
    );
    await player.flushCommands();
    await playbackSample(await job());
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    await player.flushCommands();
    await controller.playbackIntent({
      'loop': {'start_ms': null, 'end_ms': null},
    });
    await controller.flushPlaybackProgress();
    final current = await job();
    _check(
      api.imports.isEmpty &&
          controller.lastSubmittedJobId == null &&
          const [
            'needs_manual',
            'interrupted',
            'awaiting_retry',
          ].contains(current['state']) &&
          current['cancel_requested'] == false &&
          (report['cancel_queries'] as List? ?? []).isEmpty &&
          (report['resume_queries'] as List? ?? []).isEmpty,
      'Cold close/reopen must not dispatch processing work',
    );
    _check(
      await _sha(seedDb) == originalDbSha &&
          await _sha(originalProofFile) == originalProofSha,
      'The original closed seed evidence changed',
    );
    report['jobs_after'] = [current];
    report['import_admissions'] = api.imports;
    report['inference_requested'] = false;
    report['cold_reopen_scenario_complete'] = true;
    _check(
      (report['errors'] as List).isEmpty,
      'Flutter/player reported errors',
    );
    signal('close_reopen_ready_for_normal_close');
    return;
  }
  if (phase == 'long-close') {
    // Before admission only: remove older completed playback IO from the
    // observation baseline. Never flush once the new ASR owns the App lock.
    await controller.flushPlaybackProgress();
  }
  if (resume) {
    _check(
      api.imports.isEmpty && controller.lastSubmittedJobId == null,
      'Long resume must not import or admit a new task',
    );
    nav.selectRoot(ShellPageId.progress);
    await frame();
    await controller.refreshProcessing();
    Map original() => controller.processingJobs.singleWhere(
      (j) => j['request_id'] == report['job_id'],
    );
    _check(
      const [
            'needs_manual',
            'interrupted',
            'awaiting_retry',
          ].contains(original()['state']) &&
          original()['cancel_requested'] == false,
      'Original long task must await explicit cold Resume',
    );
    report['job_before_resume'] = Map<String, dynamic>.from(original());
    save();
    final readiness = Stopwatch()..start();
    while (!(original()['allowed_actions'] as List).contains('resume') &&
        readiness.elapsed.inSeconds < 20) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      await controller.refreshProcessing();
    }
    _check(
      (original()['allowed_actions'] as List).contains('resume'),
      'Original long task did not expose Resume after reconciliation',
    );
    await _press(capture, ValueKey('resume-job-${report['job_id']}'));
    await _until(
      () => (report['resume_queries'] as List? ?? []).any(
        (entry) => (entry as Map).containsKey('response'),
      ),
      'Actual long Resume query did not complete',
    );
    report['resume_requested'] = true;
    report['import_admissions'] = api.imports;
  } else {
    nav.selectRoot(ShellPageId.import);
    await frame();
    FilePickerPlatform.instance = _ProofPicker([files['audio']!], report);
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
      'Long media selection did not finish',
    );
    await _press(capture, const ValueKey('start-course'));
    await _until(
      () => controller.lastSubmittedJobId != null,
      'Long GPU task was not admitted',
    );
    report['job_id'] = controller.lastSubmittedJobId;
    _check(
      api.imports.length == 1 && controller.materialId == material,
      'Long admission must retain the existing cached course',
    );
  }
  if (!resume) signal('admitted');
  final waiting = Stopwatch()..start();
  Map<String, dynamic> current = await job();
  while (current['state'] != 'active' || current['stage'] != 'asr') {
    _check(
      !const [
            'completed',
            'needs_manual',
            'cancelled',
            'awaiting_retry',
            'interrupted',
          ].contains(current['state']) &&
          waiting.elapsed.inMinutes < 10,
      'Long task did not enter real ASR: $current',
    );
    await Future<void>.delayed(const Duration(milliseconds: 100));
    current = await job();
  }
  if (resume) {
    signal('admitted', facts: {'resumed_original': true, 'job': current});
  }
  report['asr_active_observed_utc'] = DateTime.now().toUtc().toIso8601String();
  nav.selectRoot(ShellPageId.study);
  await frame();
  await _press(capture, const ValueKey('play-pause'));
  await _until(
    () => controller.playback?['playing'] == true,
    'Cached course did not play during ASR',
  );
  await player.flushCommands();
  await playbackSample(current);
  await _press(capture, const ValueKey('play-pause'));
  await _until(
    () => controller.playback?['playing'] == false,
    'Pause was blocked by the long App lock',
  );
  await player.flushCommands();
  _check(
    const ['yes', 'true'].contains(await player.readPlaybackProperty('pause')),
    'Native pause confirmation missing',
  );
  await controller.playbackIntent({
    'rate': {'rate': 1.25},
  });
  await _press(capture, const ValueKey('play-pause'));
  await _until(
    () => controller.playback?['playing'] == true,
    'Cached playback did not resume',
  );
  await player.flushCommands();
  _check(
    double.tryParse(await player.readPlaybackProperty('speed') ?? '') == 1.25,
    'Native speed did not follow Rust view',
  );
  signal(
    'overlap_active',
    facts: {
      'job': current,
      'playback': playbackView(),
      'native': await properties(),
    },
  );
  final controlFile = File(
    '${root.path}/${phase == 'long-close' ? 'long-close-observed.json' : 'long-control.json'}',
  );
  final controlErrorFile = File('${root.path}/long-control-error.json');
  Map<String, dynamic>? control;
  final sampleTimer = Stopwatch()..start();
  while (control == null) {
    if (await controlErrorFile.exists()) {
      final failure = gpuOfflineLongControlError(
        jsonDecode(await controlErrorFile.readAsString()) as Map,
        report['job_id'] as String,
        pid,
      );
      report['observer_failure'] = failure;
      save();
      throw StateError(
        'Long observer failure: ${jsonEncode(failure['failure'])}',
      );
    }
    current = await job();
    _check(
      current['state'] != 'cancelled' && current['state'] != 'interrupted',
      'Long task unexpectedly stopped',
    );
    if (phase == 'long-cancel' || phase == 'long-close') {
      _check(
        const ['queued', 'active', 'restoring'].contains(current['state']),
        'Cancel window ended before observer control',
      );
    }
    if (await controlFile.exists()) {
      Map? value;
      try {
        value = jsonDecode(await controlFile.readAsString()) as Map;
      } on FormatException {
        /* Wait for the complete atomic runner message. */
      }
      if (value != null) {
        control = gpuOfflineLongControl(
          value,
          phase,
          report['job_id'] as String,
          pid,
        );
      }
    }
    if (sampleTimer.elapsedMilliseconds >= 2000) {
      await playbackSample(current);
      sampleTimer.reset();
    }
    await Future<void>.delayed(const Duration(milliseconds: 100));
  }
  report['control'] = control;
  final observedPlan =
      ((control['evidence'] as Map)['plans'] as List)
              .whereType<Map>()
              .singleWhere(
                (entry) => entry['request_id'] == report['job_id'],
              )['plan']
          as Map;
  final decodedDuration =
      (observedPlan['total_frames'] as int) *
      1000 ~/
      (observedPlan['sample_rate'] as int);
  report['decoded_timeline'] = {
    'source_duration_ms': input['source']['duration_ms'],
    'asr_plan_frames': observedPlan['total_frames'],
    'asr_plan_sample_rate_hz': observedPlan['sample_rate'],
    'asr_plan_duration_ms': decodedDuration,
    'source_difference_ms':
        decodedDuration - (input['source']['duration_ms'] as int),
    'decoded_pcm_verified': (control['evidence'] as Map)['decoded_pcm'] is Map,
    'scope': 'Container duration difference is diagnostic; the runner verifies the production Decode output, not a guessed time tolerance',
  };
  _check(
    (report['active_asr_playback_samples'] as int? ?? 0) > 0,
    'No real ASR/playback overlap was observed',
  );
  if (phase == 'long-close') {
    await playbackSample(current);
    current =
        await job(); // Independent queue read, never waits for App/library.
    _check(
      current['state'] == 'active' &&
          current['stage'] == 'asr' &&
          current['cancel_requested'] == false &&
          controller.playback?['playing'] == true,
      'Missed the actual running close window',
    );
    final disk = await controller.outbox.pending();
    final pending = gpuOfflineLongPendingPlayback(
      report['writes'] as List? ?? [],
      disk,
      material!,
      DateTime.parse(report['asr_active_observed_utc'] as String),
    );
    final armed = <String, dynamic>{
      'schema_version': 1,
      'phase': phase,
      'gui_pid': pid,
      'request_id': report['job_id'],
      'at_utc': DateTime.now().toUtc().toIso8601String(),
      'job': current,
      'playback': playbackView(),
      'active_asr_playback_samples': report['active_asr_playback_samples'],
      'pending_playback': pending,
      'outbox_pending': [for (final value in disk) value.toJson()],
      'observer': control,
    };
    report['close_scenario_armed'] = true;
    report['pending_playback_at_close'] = pending;
    report['status'] = 'armed';
    report['close_request_origin'] = 'external_windows_wm_close';
    report['inference_requested'] = true;
    report['import_admissions'] = api.imports;
    save();
    final armedFile = File('${root.path}/long-close-armed.json');
    _check(!await armedFile.exists(), 'Close evidence must be new');
    final staged = File('${armedFile.path}.part');
    await staged.writeAsString(jsonEncode(armed), flush: true);
    await staged.rename(armedFile.path);
    signal('close_armed', facts: {'pending_playback_count': pending.length});
    // Only the external supervisor may send WM_CLOSE. Do not return into the
    // development finally, pause, cancel, flush or initiate a second close.
    while (true) {
      if (await controlErrorFile.exists()) {
        final failure = gpuOfflineLongControlError(
          jsonDecode(await controlErrorFile.readAsString()) as Map,
          report['job_id'] as String,
          pid,
        );
        report['observer_failure'] = failure;
        save();
        throw StateError(
          'External WM_CLOSE supervision failed: ${jsonEncode(failure['failure'])}',
        );
      }
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
  }
  if (phase == 'long-cancel') {
    _check(
      current['state'] == 'active' && current['stage'] == 'asr',
      'Cancel control missed active ASR',
    );
    nav.selectRoot(ShellPageId.progress);
    await frame();
    await controller.refreshProcessing(); // Independent queue projection, not App/library refresh.
    signal('cancel_requested', facts: {'job': current});
    await _press(capture, ValueKey('cancel-job-${report['job_id']}'));
    do {
      current = await job();
      _check(
        !const [
          'completed',
          'needs_manual',
          'awaiting_retry',
          'interrupted',
        ].contains(current['state']),
        'Cancellation did not settle normally',
      );
      if (current['state'] != 'cancelled') {
        await Future<void>.delayed(const Duration(milliseconds: 100));
      }
    } while (current['state'] != 'cancelled');
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    await player.flushCommands();
    final settled = Stopwatch()..start();
    for (final seconds in [0, 5, 15, 30]) {
      final remaining = seconds * 1000 - settled.elapsedMilliseconds;
      if (remaining > 0) {
        await Future<void>.delayed(Duration(milliseconds: remaining));
      }
      final retained = await job();
      _check(
        retained['state'] == 'cancelled' && !controller.closing,
        'GUI must remain open with terminal cancellation',
      );
      signal(
        'post_cancel_${seconds}s',
        facts: {
          'job': retained,
          'native': await properties(),
          'gui_still_open': true,
          'observation_target_seconds': seconds,
          'actual_since_settled_ms': settled.elapsedMilliseconds,
        },
      );
      final acknowledgement = await _waitLongResourceAck(
        root,
        'post_cancel_${seconds}s',
      );
      (report.putIfAbsent(
        'resource_observation_acks',
        () => <dynamic>[],
      ) as List).add(acknowledgement);
      save();
    }
    report['cancellation_settled'] = true;
  } else {
    while (!const [
      'completed',
      'needs_manual',
      'awaiting_retry',
      'interrupted',
      'cancelled',
    ].contains(current['state'])) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
      current = await job();
    }
    _check(
      const ['completed', 'needs_manual'].contains(current['state']),
      'Complete ASR has an unresolved task outcome',
    );
    report['course_completed'] = current['state'] == 'completed';
    if (current['state'] != 'completed') report['post_asr_issue'] = current;
    report['asr_manifest_observed'] = true;
    signal(
      'asr_complete',
      facts: {'job': current, 'course_completed': report['course_completed']},
    );
    await controller.playbackIntent({'pause': <String, dynamic>{}});
    await player.flushCommands();
    await Future<void>.delayed(const Duration(seconds: 5));
    signal(
      'post_complete_idle',
      facts: {'native': await properties(), 'gui_still_open': true},
    );
  }
  await controller.playbackIntent({
    'loop': {'start_ms': null, 'end_ms': null},
  });
  await controller
      .flushPlaybackProgress(); // Only after long work released App.
  _check(
    await _sha(seedDb) == originalDbSha &&
        await _sha(originalProofFile) == originalProofSha,
    'The original closed seed evidence changed',
  );
  _check(
    !resume || (api.imports.isEmpty && controller.lastSubmittedJobId == null),
    'Long Resume admitted new work',
  );
  report['import_admissions'] = api.imports;
  report['resource_scenario_complete'] = true;
  report['jobs_after'] = [await job()];
  report['inference_requested'] = true;
  _check((report['errors'] as List).isEmpty, 'Flutter/player reported errors');
  signal('ready_for_normal_close');
}
