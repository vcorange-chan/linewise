import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

// Existing locked transitive dependency; this contract adds no dependency.
// ignore: depend_on_referenced_packages
import 'package:crypto/crypto.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;
import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:uuid/uuid.dart';

const _sourceBytes = 5091328;
const _sourceHash =
    'f02b6487426090acbb0a3afca64a4502f96eeadc6df74850a5f3fa03f8a011c8';
const _callLimit = Duration(seconds: 10);
// Request identities from this SHA-pinned, explicitly opted-in private fixture.
const _requestIds = [
  '01a14fa6-5492-7eab-8ab4-4b8a9fc9e055',
  '01a15004-dc13-7959-838f-8b17a19495bb',
  '01a15006-aa12-7fdf-901b-91149f03f5de',
  '01a15041-c7fc-754c-8f55-927241934bce',
  '01a1567b-155a-7fbc-a08f-4ddfaee65399',
  '01a15727-4e4f-7d62-bd0f-cc0beb3aad79',
  '01a15910-bb5c-7e86-8cb1-ff2ec2751cb5',
  '01a15911-4c3d-7979-a8ff-d4da6d0fa1f4',
  '01a1638b-bfa9-7fcd-a7f1-ca209801ec46',
  '01a1638e-b96c-74d7-b850-d09daa0a3a93',
  '01a163a9-f1fc-7fd2-abd5-bbb00e42610e',
];
const _states = [
  'cancelled',
  'completed',
  'completed',
  'completed',
  'cancelled',
  'cancelled',
  'completed',
  'completed',
  'cancelled',
  'cancelled',
  'needs_manual',
];

void _check(bool condition, String message) {
  // Do not pass private course objects to matchers that print actual values.
  if (!condition) throw StateError(message);
}

void _same(Object? actual, Object? expected, String label) => _check(
  jsonEncode(actual) == jsonEncode(expected),
  '$label differs; inspect the private proof',
);

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

Future<String> _sha(File file) async =>
    (await sha256.bind(file.openRead()).first).toString();

String _path(String value) {
  final normalized = value.replaceAll('\\', '/');
  return Platform.isWindows ? normalized.toLowerCase() : normalized;
}

Future<Directory> _privateCase(String value) async {
  var checkout = Directory.current.absolute;
  while (!await File('${checkout.path}/Cargo.toml').exists() ||
      !await File('${checkout.path}/apps/linewise_app/pubspec.yaml').exists()) {
    final parent = checkout.parent;
    _check(parent.path != checkout.path, 'Cannot locate the checkout target');
    checkout = parent;
  }
  final target = _path(
    await Directory('${checkout.path}/target').resolveSymbolicLinks(),
  );
  final requested = Directory(value).absolute;
  final parent = _path(await requested.parent.resolveSymbolicLinks());
  _check(
    parent == target || parent.startsWith('$target/'),
    'Proof root must have an existing parent inside this checkout target',
  );
  if (await requested.exists()) {
    final actual = _path(await requested.resolveSymbolicLinks());
    _check(actual.startsWith('$target/'), 'Proof root escaped checkout target');
    _check(await requested.list().isEmpty, 'Use a fresh empty proof root');
  } else {
    await requested.create();
  }
  return requested.createTemp('snapshot-');
}

Map<String, dynamic> _word(echo.WordSpan value) => {
  'start_ms': value.startMs.toString(),
  'end_ms': value.endMs.toString(),
  'text': value.text,
  'confidence': value.confidence,
};

Map<String, dynamic> _subtitle(echo.Subtitle value) => {
  'lang': value.lang,
  'cues': [
    for (final cue in value.cues)
      {
        'id': cue.id.toString(),
        'start_ms': cue.startMs.toString(),
        'end_ms': cue.endMs.toString(),
        'end_estimated': cue.endEstimated,
        'text': cue.text,
        'words': cue.words.map(_word).toList(),
      },
  ],
};

Map<String, dynamic> _material(native.Material value) => {
  'material_id': value.materialId,
  'source_hash': value.sourceHash,
  'processing_fingerprint': value.processingFingerprint,
  'raw': _subtitle(value.raw),
  'linear': _subtitle(value.linear),
  'sentences': [
    for (final sentence in value.sentences)
      {
        'id': sentence.id.toString(),
        'first_cue_index': sentence.firstCueIndex,
        'last_cue_index': sentence.lastCueIndex,
        'start_ms': sentence.startMs.toString(),
        'end_ms': sentence.endMs.toString(),
        'raw_text': sentence.rawText,
        'words': sentence.words.map(_word).toList(),
        'fidelity': sentence.fidelity.name,
      },
  ],
};

Future<dynamic> _query(Map<String, dynamic> command) async => jsonDecode(
  await native
      .workspaceCommand(commandJson: jsonEncode(command))
      .timeout(_callLimit),
);

void _queueCheck(Map<String, dynamic> queue) {
  final visible = (queue['jobs'] as List).map(_map).toList();
  _check(visible.length == 1, 'Only the one non-hidden job may be listed');
  final job = visible.single;
  _check(job['request_id'] == _requestIds.last, 'Wrong visible job UUID');
  _check(job['enqueue_seq'] == 11, 'Only sequence eleven may be visible');
  _check(job['state'] == 'needs_manual', 'Visible job state changed');
}

Future<List<Map<String, dynamic>>> _retainedJobs() async {
  final retained = <Map<String, dynamic>>[];
  for (final (index, id) in _requestIds.indexed) {
    final value = await _query({
      'queue_get': {'request_id': id},
    });
    _check(value != null, 'An original retained job was not returned');
    final job = _map(value);
    retained.add(job);
    _check(job['request_id'] == id, 'Retained job UUID changed');
    _check(job['enqueue_seq'] == index + 1, 'Retained job sequence changed');
    _check(job['state'] == _states[index], 'Retained job state changed');
    _check(job['hidden'] == (index < 10), 'Retained visibility changed');
  }
  return retained;
}

Future<void> _snapshot(Map<String, dynamic> proof) async {
  final library = (await _query({'library': {}}) as List).map(_map).toList();
  proof['library'] = library;
  _check(library.length == 2, 'Frozen snapshot must contain two materials');
  final values = <Map<String, dynamic>>[];
  proof['materials'] = values;
  var sentenceCount = 0;
  for (final item in library) {
    final id = item['material_id'] as String;
    final material = await native
        .getMaterial(materialId: id)
        .timeout(_callLimit);
    _check(material != null, 'An existing material was not returned');
    final existing = material!;
    final value = <String, dynamic>{'get_material': _material(existing)};
    values.add(value);
    final course = _map(
      await _query({
        'course': {'material_id': id},
      }),
    );
    value['course'] = course;
    final exported = _map(
      await _query({
        'export': {'material_id': id},
      }),
    );
    value['export'] = exported;
    _same(exported, course, 'Course/export');
    final count = (course['sentences'] as List).length;
    _check(
      count == existing.sentences.length,
      'Material sentence count differs',
    );
    _check(count == item['sentence_count'], 'Library sentence count differs');
    sentenceCount += count;
  }
  _check(sentenceCount == 3, 'Frozen snapshot must retain three sentences');
  proof['sentence_count'] = sentenceCount;
  final queue = _map(await _query({'queue_snapshot': {}}));
  proof['queue'] = queue;
  _queueCheck(queue);
  proof['retained_jobs'] = await _retainedJobs();
}

Future<Map<String, dynamic>> _header(File file) async {
  final handle = await file.open();
  try {
    final bytes = await handle.read(100);
    _check(bytes.length == 100, 'Closed database header is incomplete');
    _check(
      ascii.decode(bytes.take(16).toList()) == 'SQLite format 3\u0000',
      'Closed database header is not SQLite',
    );
    final data = ByteData.sublistView(bytes);
    return {
      'user_version': data.getUint32(60, Endian.big),
      'writer_library_version': data.getUint32(96, Endian.big),
    };
  } finally {
    await handle.close();
  }
}

void _currentHeader(Map<String, dynamic> value) {
  _check(
    value['user_version'] == 20,
    'Closed private database must be schema20',
  );
  _check(
    value['writer_library_version'] == 3051003,
    'Closed database must identify the packaged SQLite 3.51.3 writer',
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final sourcePath = Platform.environment['LINEWISE_DATABASE_SNAPSHOT'];
  final proofPath = Platform.environment['LINEWISE_DATABASE_PROOF_DIR'];
  final configured = [
    dll,
    sourcePath,
    proofPath,
  ].every((value) => value != null && value.trim().isNotEmpty);
  test(
    'packaged DLL preserves the frozen healthy database across connection reopen',
    () async {
      final root = await _privateCase(proofPath!);
      final source = File(sourcePath!);
      final libraryPath = dll!;
      final database = File('${root.path}/current.sqlite');
      final output = File('${root.path}/proof.private.json');
      final started = DateTime.now().toUtc();
      final proof = <String, dynamic>{
        'schema_version': 1,
        'status': 'running',
        'started_utc': started.toIso8601String(),
        'dll': dll,
        'source_snapshot': source.path,
        'private_database': database.path,
        'planned_learning_writes': 8,
        'unique_learning_writes': 0,
        'replays_after_reopen': 0,
        'services_configured': false,
        'credentials_loaded': false,
        'processing_submissions': 0,
        'processing_resumes': 0,
        'models_run': 0,
        'network_capture_performed': false,
        'no_dispatch_basis':
            'No service configuration, credentials, processing submission or '
            'resume; FFI opens its suspended runtime and all eleven original '
            'job identities/states remain unchanged.',
        'typed_material_encoding': 'BigInt fields preserved as decimal strings',
        'scope':
            'Private copy of one frozen healthy backup; connection close/reopen '
            'in this test process only, not OS restart, GUI, course creation, '
            'model, playback or general corruption-repair acceptance.',
      };
      Uint8List? before;
      var initialized = false;
      var sessionMayBeOpen = false;
      var closeUnconfirmed = false;
      String? failure;
      final closes = <Map<String, dynamic>>[];
      proof['close_calls'] = closes;
      Future<void> close(String phase) async {
        final record = <String, dynamic>{'phase': phase, 'completed': false};
        closes.add(record);
        closeUnconfirmed = true;
        await native.closeSession().timeout(_callLimit);
        record['completed'] = true;
        closeUnconfirmed = false;
        sessionMayBeOpen = false;
      }

      try {
        before = await source.readAsBytes();
        final sourceSha = sha256.convert(before).toString();
        proof['source_before'] = {'bytes': before.length, 'sha256': sourceSha};
        _check(before.length == _sourceBytes, 'Wrong frozen snapshot size');
        _check(sourceSha == _sourceHash, 'Wrong frozen snapshot SHA256');
        proof['source_header'] = await _header(source);
        final wal = File('${source.path}-wal');
        _check(
          !await wal.exists() || await wal.length() == 0,
          'The frozen main-file snapshot must be checkpointed before copying',
        );
        await source.copy(database.path);
        _check(
          await _sha(database) == sourceSha,
          'Private copy SHA256 differs',
        );
        proof['dll_sha256'] = await _sha(File(libraryPath));
        await RustLib.init(externalLibrary: ExternalLibrary.open(libraryPath));
        initialized = true;
        sessionMayBeOpen = true;
        await native.openSession(dbPath: database.path).timeout(_callLimit);
        final first = <String, dynamic>{};
        proof['first'] = first;
        await _snapshot(first);
        proof['initial_learning_settings'] = await _query({
          'learning_settings': {},
        });
        final writes = <Map<String, dynamic>>[];
        proof['learning_writes'] = writes;
        final requestIds = <String>{};
        const desired = [0.85, 0.855, 0.86, 0.865, 0.87, 0.875, 0.88, 0.885];
        final now = DateTime.now().millisecondsSinceEpoch;
        for (final (index, retention) in desired.indexed) {
          final id = const Uuid().v7();
          _check(requestIds.add(id), 'Learning request UUID was repeated');
          final request = <String, dynamic>{
            'set_learning_settings': {
              'request_id': id,
              'desired_retention': retention,
              'now_ms': now + index,
            },
          };
          final record = <String, dynamic>{'request': request};
          writes.add(record);
          final saved = _map(await _query(request));
          record['saved'] = saved;
          _check(
            ((saved['desired_retention'] as num).toDouble() - retention).abs() <
                0.0000001,
            'Learning write did not return the requested f32 retention',
          );
          final persisted = await _query({'learning_settings': {}});
          record['queried'] = persisted;
          _same(persisted, saved, 'Immediate learning settings');
          proof['unique_learning_writes'] = writes.length;
        }
        final finalSettings = writes.last['saved'];
        final afterWrites = _map(await _query({'queue_snapshot': {}}));
        proof['queue_after_writes'] = afterWrites;
        _queueCheck(afterWrites);
        final retainedAfterWrites = await _retainedJobs();
        proof['retained_jobs_after_writes'] = retainedAfterWrites;
        _same(
          retainedAfterWrites,
          first['retained_jobs'],
          'Retained jobs after writes',
        );
        _same(
          afterWrites['jobs'],
          _map(first['queue'])['jobs'],
          'Jobs after writes',
        );
        await close('first');
        final firstHeader = await _header(database);
        proof['first_closed_header'] = firstHeader;
        _currentHeader(firstHeader);
        sessionMayBeOpen = true;
        await native.openSession(dbPath: database.path).timeout(_callLimit);
        final reopenedSettings = await _query({'learning_settings': {}});
        proof['reopened_learning_settings'] = reopenedSettings;
        _same(reopenedSettings, finalSettings, 'Reopened learning settings');
        for (final record in writes) {
          final replay = await _query(_map(record['request']));
          record['replayed_after_reopen'] = replay;
          _same(replay, record['saved'], 'Same UUID/payload learning replay');
          final current = await _query({'learning_settings': {}});
          _same(
            current,
            finalSettings,
            'Old replay must not restore old settings',
          );
          proof['replays_after_reopen'] =
              (proof['replays_after_reopen'] as int) + 1;
        }
        final reopened = <String, dynamic>{};
        proof['reopened'] = reopened;
        await _snapshot(reopened);
        _same(reopened['library'], first['library'], 'Reopened library');
        _same(
          reopened['materials'],
          first['materials'],
          'Reopened material/course/export',
        );
        _same(
          _map(reopened['queue'])['jobs'],
          _map(first['queue'])['jobs'],
          'Reopened jobs',
        );
        _same(
          reopened['retained_jobs'],
          first['retained_jobs'],
          'Reopened retained jobs',
        );
        await close('reopened');
        final finalHeader = await _header(database);
        proof['final_closed_header'] = finalHeader;
        _currentHeader(finalHeader);
        proof['status'] = 'passed';
      } catch (error, stack) {
        failure = 'The private database contract failed';
        proof['status'] = 'failed';
        proof['private_error'] = error.toString();
        proof['private_stack'] = stack.toString();
      } finally {
        if (initialized && sessionMayBeOpen && !closeUnconfirmed) {
          try {
            await close('failure_cleanup');
          } catch (error, stack) {
            failure = 'Private session close was not confirmed';
            proof['status'] = 'failed';
            proof['private_close_error'] = error.toString();
            proof['private_close_stack'] = stack.toString();
          }
        }
        proof['close_unconfirmed'] = closeUnconfirmed;
        if (initialized) {
          try {
            RustLib.dispose();
          } catch (error, stack) {
            failure = 'Native bridge disposal failed';
            proof['status'] = 'failed';
            proof['private_dispose_error'] = error.toString();
            proof['private_dispose_stack'] = stack.toString();
          }
        }
        if (before != null) {
          try {
            final after = await source.readAsBytes();
            var identical = before.length == after.length;
            for (var index = 0; identical && index < before.length; index++) {
              identical = before[index] == after[index];
            }
            proof['source_after'] = {
              'bytes': after.length,
              'sha256': sha256.convert(after).toString(),
            };
            proof['source_byte_for_byte_unchanged'] = identical;
            if (!identical) {
              failure = 'Frozen source snapshot changed';
              proof['status'] = 'failed';
            }
          } catch (error, stack) {
            failure = 'Frozen source comparison could not be completed';
            proof['status'] = 'failed';
            proof['private_source_error'] = error.toString();
            proof['private_source_stack'] = stack.toString();
          }
        }
        proof['ended_utc'] = DateTime.now().toUtc().toIso8601String();
        proof['elapsed_ms'] = DateTime.now()
            .toUtc()
            .difference(started)
            .inMilliseconds;
        await output.writeAsString(
          const JsonEncoder.withIndent('  ').convert(proof),
        );
      }
      if (failure != null) {
        fail('$failure; inspect private proof at ${output.path}');
      }
      // ignore: avoid_print
      print('DATABASE_SNAPSHOT_PROOF|${output.path}');
    },
    skip: configured ? false : 'Explicit packaged DLL, frozen healthy snapshot and fresh target proof root required',
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
