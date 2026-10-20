import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _time = 1792500000000;
String _id(int number) =>
    '019a0000-0000-7000-8000-${number.toString().padLeft(12, '0')}';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
String _business(String message) =>
    message.split('\n\nStack backtrace:\n').first;
Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

Future<Map<String, dynamic>> _observe(
  Future<dynamic> Function() operation,
) async {
  try {
    return {'result': await operation()};
  } on AnyhowException catch (error) {
    return {'business_error': _business(error.message)};
  }
}

Future<List<Map<String, dynamic>>> _rpc(
  String executable,
  File database,
  Directory owned,
  String phase,
  List<Map<String, dynamic>> commands,
) async {
  final script = File('${owned.path}/rpc-$phase.jsonl');
  await script.writeAsString(
    '${commands.indexed.map((entry) => jsonEncode({'jsonrpc': '2.0', 'id': entry.$1 + 1, 'method': 'workspace_command', 'params': entry.$2['command']})).join('\n')}\n',
  );
  final process = await Process.run(executable, [
    '--db',
    database.path,
    '--script',
    script.path,
  ]);
  await File('${owned.path}/rpc-$phase.stdout')
      .writeAsString(process.stdout as String);
  await File('${owned.path}/rpc-$phase.stderr')
      .writeAsString(process.stderr as String);
  expect(process.exitCode, 0, reason: '${process.stderr}');
  final responses = (process.stdout as String)
      .trim()
      .split('\n')
      .map((line) => _map(jsonDecode(line)))
      .toList();
  expect(responses, hasLength(commands.length));
  return [
    for (final (index, response) in responses.indexed)
      (() {
        expect(response['id'], index + 1);
        if (response['error'] != null) {
          return <String, dynamic>{
            'business_error': _business(
              _map(response['error'])['message'] as String,
            ),
          };
        }
        return <String, dynamic>{'result': response['result']};
      })(),
  ];
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final root = Platform.environment['LINEWISE_CLOUD_INTEROP_ROOT'];
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  test(
    'actual completed cloud course learning and learned-review fork replay identically across FFI and RPC',
    () async {
      final fixture = Directory(root!);
      final owned = await fixture.createTemp('learning-');
      final source = File('${fixture.path}/source.sqlite');
      final before = await source.readAsBytes();
      final mid = (await File(
        '${fixture.path}/material-id.txt',
      ).readAsString()).trim();
      final ffiDb = await source.copy('${owned.path}/ffi.sqlite');
      final rpcDb = await source.copy('${owned.path}/rpc.sqlite');
      final first = <Map<String, dynamic>>[];
      final second = <Map<String, dynamic>>[];
      final ffiFirst = <Map<String, dynamic>>[];
      final ffiSecond = <Map<String, dynamic>>[];
      Future<dynamic> command(
        List<Map<String, dynamic>> commands,
        List<Map<String, dynamic>> outcomes,
        String label,
        Map<String, dynamic> payload,
      ) async {
        commands.add({'label': label, 'command': payload});
        final observation = await _observe(() => _query(payload));
        outcomes.add(observation);
        expect(observation['business_error'], isNull, reason: label);
        return observation['result'];
      }

      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      late Map<String, dynamic> dictation, rate, review;
      late String revisedMid;
      late Map<String, dynamic> baseline, restored;
      try {
        await native.openSession(dbPath: ffiDb.path);
        try {
          final material = await native.getMaterial(materialId: mid);
          expect(material, isNotNull);
          expect(material!.sentences, hasLength(2));
          expect(
            material.sentences.every((sentence) => sentence.words.isEmpty),
            isTrue,
          );
          baseline = _map(
            await command(first, ffiFirst, 'original_before', {
              'course': {'material_id': mid},
            }),
          );
          final sentences = baseline['sentences'] as List;
          expect(sentences, hasLength(2));
          final sid = _map(sentences.first)['sentence_id'];
          dictation = {
            'dictation': {
              'request_id': _id(91001),
              'material_id': mid,
              'sentence_id': sid,
              'input': 'deliberately wrong',
              'composition_active': false,
              'now_ms': _time,
            },
          };
          final scored = _map(
            await command(first, ffiFirst, 'dictation', dictation),
          );
          expect(scored['outcome'], 'scored');
          expect(
            (scored['tokens'] as List).any(
              (token) => token['verdict'] == 'wrong',
            ),
            isTrue,
          );
          expect(
            await command(first, ffiFirst, 'dictation_replay', dictation),
            scored,
          );
          rate = {
            'rate': {
              'request_id': _id(91002),
              'material_id': mid,
              'sentence_id': sid,
              'rating': 'good',
              'now_ms': _time + 60000,
              'utc_offset_minutes': 600,
            },
          };
          final rated = _map(
            await command(first, ffiFirst, 'good_rating', rate),
          );
          expect(rated['sentence_id'], sid);
          expect(rated['is_new'], isFalse);
          expect(rated['due_at'], greaterThan(_time + 60000));
          expect(await command(first, ffiFirst, 'rating_replay', rate), rated);
          review = {
            'review': {
              'request_id': _id(91003),
              'material_id': mid,
              'sentence_id': sid,
              'action': 'restore',
              'now_ms': _time + 120000,
            },
          };
          restored = _map(
            await command(first, ffiFirst, 'restore_learned_sentence', review),
          );
          revisedMid = restored['material_id'] as String;
          expect(revisedMid, isNot(mid));
          final revisedSentences = restored['sentences'] as List;
          expect(revisedSentences, hasLength(2));
          expect(revisedSentences.first['sentence_id'], isNot(sid));
          expect(revisedSentences.first['restored'], isTrue);
          for (var index = 0; index < 2; index++) {
            for (final field in [
              'raw_text',
              'clean_text',
              'start_ms',
              'end_ms',
              'translation',
            ]) {
              expect(
                revisedSentences[index][field],
                sentences[index][field],
                reason: field,
              );
            }
            expect(revisedSentences[index]['translation'], isNotEmpty);
          }
          expect(
            await command(first, ffiFirst, 'review_replay', review),
            restored,
          );
          for (final (label, id) in [
            ('original', mid),
            ('revision', revisedMid),
          ]) {
            final course = await command(first, ffiFirst, '${label}_course', {
              'course': {'material_id': id},
            });
            expect(course, label == 'original' ? baseline : restored);
            expect(
              await command(first, ffiFirst, '${label}_export', {
                'export': {'material_id': id},
              }),
              course,
            );
          }
          final summary = _map(
            await command(first, ffiFirst, 'due_review_summary', {
              'review_queue_summary': {
                'now_ms': _time + 30 * 86400000,
                'utc_offset_minutes': 600,
              },
            }),
          );
          final entries = summary['entries'] as List;
          expect(entries, hasLength(1));
          expect(entries.first['material_id'], mid);
          expect(entries.first['sentence_id'], sid);
          expect(entries.first['is_new'], isFalse);
        } finally {
          await native.closeSession();
        }
        await native.openSession(dbPath: ffiDb.path);
        try {
          for (final (label, payload, expected) in [
            ('dictation_after_reopen', dictation, ffiFirst[1]['result']),
            ('rating_after_reopen', rate, ffiFirst[3]['result']),
            ('review_after_reopen', review, restored),
          ]) {
            expect(await command(second, ffiSecond, label, payload), expected);
          }
          for (final (label, payload) in [
            (
              'dictation_uuid_conflict',
              {
                'dictation': {
                  ..._map(dictation['dictation']),
                  'input': 'changed',
                },
              },
            ),
            (
              'rating_uuid_conflict',
              {
                'rate': {..._map(rate['rate']), 'rating': 'again'},
              },
            ),
            (
              'review_uuid_conflict',
              {
                'review': {..._map(review['review']), 'action': 'use_clean'},
              },
            ),
          ]) {
            second.add({'label': label, 'command': payload});
            final failure = await _observe(() => _query(payload));
            ffiSecond.add(failure);
            expect(
              failure['business_error'],
              contains('Conflict'),
              reason: label,
            );
          }
          for (final query in first.where(
            (entry) => [
              'original_course',
              'original_export',
              'revision_course',
              'revision_export',
              'due_review_summary',
            ].contains(entry['label']),
          )) {
            final index = first.indexOf(query);
            expect(
              await command(
                second,
                ffiSecond,
                '${query['label']}_after_reopen',
                _map(query['command']),
              ),
              ffiFirst[index]['result'],
            );
          }
        } finally {
          await native.closeSession();
        }
      } finally {
        RustLib.dispose();
      }
      final rpcFirst = await _rpc(headless!, rpcDb, owned, 'initial', first);
      final rpcSecond = await _rpc(headless, rpcDb, owned, 'reopened', second);
      expect(
        rpcFirst,
        ffiFirst,
        reason: 'Every initial response must match in full',
      );
      expect(
        rpcSecond,
        ffiSecond,
        reason:
            'Every reopened replay/conflict/query response must match in full',
      );
      expect(await source.readAsBytes(), before);
      await File('${owned.path}/proof.json').writeAsString(
        const JsonEncoder.withIndent('  ').convert({
          'status': 'passed',
          'source_backup': source.path,
          'source_backup_unchanged': true,
          'ffi_database': ffiDb.path,
          'rpc_database': rpcDb.path,
          'material_id': mid,
          'revised_material_id': revisedMid,
          'time_ms': _time,
          'initial_commands': first,
          'reopened_commands': second,
          'ffi_initial': ffiFirst,
          'ffi_reopened': ffiSecond,
          'rpc_initial': rpcFirst,
          'rpc_reopened': rpcSecond,
          'provider_configuration_or_processing_commands_sent': false,
          'timing_evidence':
              'Original cue-only timing retained; no invented word spans.',
          'scope': 'Two owned copies of an actual completed cloud GUI course: wrong-word scoring, Good rating, learned-sentence Restore revision, original/revision queries, actual close/reopen, same-UUID replay and changed-input conflicts. No microphone, human listening, new inference, or formal user workspace claim. SQL persistence audit is separate.',
        }),
      );
      // ignore: avoid_print
      print('COMPLETED_CLOUD_LEARNING_PROOF|${owned.path}');
    },
    skip: root == null || dll == null || headless == null
        ? 'Explicit completed owned cloud fixture and native binaries required'
        : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
