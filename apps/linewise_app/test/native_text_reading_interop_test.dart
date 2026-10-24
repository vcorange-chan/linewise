import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

Future<Map<String, dynamic>> _wait(String requestId) async {
  for (var attempt = 0; attempt < 200; attempt++) {
    final job = _map(
      await _query({
        'queue_get': {'request_id': requestId},
      }),
    );
    if (job['state'] == 'completed') return job;
    expect(job['failure'], isNull, reason: jsonEncode(job));
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  throw StateError('Actual native TXT worker did not finish');
}

Future<List<Map<String, dynamic>>> _rpc(
  String executable,
  String database,
  Directory root,
  String phase,
  List<Map<String, dynamic>> calls,
) async {
  final script = File('${root.path}/$phase.jsonl');
  await script.writeAsString(
    '${calls.indexed.map((entry) => jsonEncode({'jsonrpc': '2.0', 'id': entry.$1 + 1, ...entry.$2})).join('\n')}\n',
  );
  final process = await Process.run(executable, [
    '--db',
    database,
    '--script',
    script.path,
    '--config',
    '${root.path}/empty-services.json',
  ]);
  await File('${root.path}/$phase.stdout')
      .writeAsString(process.stdout as String);
  await File('${root.path}/$phase.stderr')
      .writeAsString(process.stderr as String);
  expect(process.exitCode, 0, reason: '${process.stderr}');
  final responses = (process.stdout as String)
      .trim()
      .split('\n')
      .map((line) => _map(jsonDecode(line)))
      .toList();
  expect(responses, hasLength(calls.length));
  for (final (index, response) in responses.indexed) {
    expect(response['id'], index + 1);
  }
  return responses;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final rootPath = Platform.environment['LINEWISE_NATIVE_TEXT_PROOF_ROOT'];
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  test(
    'actual native TXT entries preserve reading fallback and replay after source removal',
    () async {
      final root = await Directory(rootPath!).createTemp('reading-');
      await File('${root.path}/empty-services.json')
          .writeAsString('{"profiles":[],"routes":{}}');
      final text = File('${root.path}/原文-🧭.txt');
      const source = 'Hello, original words.\n原文完整，e\u0301 stays unchanged.';
      await text.writeAsString(source);
      final audio = File('${root.path}/source.wav');
      final wav = ByteData(44 + 32000);
      void tag(int offset, String value) {
        for (final (index, byte) in ascii.encode(value).indexed) {
          wav.setUint8(offset + index, byte);
        }
      }

      tag(0, 'RIFF');
      wav.setUint32(4, wav.lengthInBytes - 8, Endian.little);
      tag(8, 'WAVE');
      tag(12, 'fmt ');
      wav.setUint32(16, 16, Endian.little);
      wav.setUint16(20, 1, Endian.little);
      wav.setUint16(22, 1, Endian.little);
      wav.setUint32(24, 16000, Endian.little);
      wav.setUint32(28, 32000, Endian.little);
      wav.setUint16(32, 2, Endian.little);
      wav.setUint16(34, 16, Endian.little);
      tag(36, 'data');
      wav.setUint32(40, 32000, Endian.little);
      await audio.writeAsBytes(wav.buffer.asUint8List());
      const id = '019a0000-0000-7000-8000-000000093001';
      final request = {
        'idempotency_key': id,
        'source_path': text.path,
        'language': 'en',
        'audio_path': audio.path,
      };
      final config = {
        'model_path': '${root.path}/absent-model.onnx',
        'job_root': '${root.path}/jobs',
      };
      final command = {
        'native_text_file': {'request': request, 'config': config},
      };
      final submit = {
        'queue_submit': {'command': command, 'now_ms': 1792500000000},
      };
      final changed = {
        'queue_submit': {
          'command': {
            'native_text_file': {
              'request': request,
              'config': {
                ...config,
                'model_path': '${root.path}/different-model.onnx',
              },
            },
          },
          'now_ms': 1792500000000,
        },
      };
      final ffiDb = '${root.path}/ffi.sqlite';
      final rpcDb = '${root.path}/rpc.sqlite';
      late Map<String, dynamic> result, course;
      late String ffiConflict;
      final jobGet = {
        'queue_get': {'request_id': id},
      };
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        await native.openSession(dbPath: ffiDb);
        await native.configureServices(
          configJson: '{"profiles":[],"routes":{}}',
          secretsJson: '{}',
        );
        try {
          await _query(submit);
          final done = await _wait(id);
          expect(done['failure'], isNull);
          result = _map(done['result']);
          course = _map(
            await _query({
              'course': {'material_id': result['material_id']},
            }),
          );
          expect(course['reading_only'], isTrue);
          expect(course['reading_notice'], contains('阅读稿'));
          final sentences = course['sentences'] as List;
          expect(sentences, hasLength(1));
          expect(sentences.single['raw_text'], source);
          expect(sentences.single['clean_text'], source);
          expect(sentences.single['start_ms'], isNull);
          expect(sentences.single['end_ms'], isNull);
          expect(sentences.single['raw_text_spans'], isEmpty);
          expect(sentences.single['clean_text_spans'], isEmpty);
          expect(
            await native.getMaterial(
              materialId: result['material_id'] as String,
            ),
            isNull,
          );
        } finally {
          await native.closeSession();
        }
        final courseQuery = {
          'course': {'material_id': result['material_id']},
        };
        final direct = {
          'method': 'process_native_text_file',
          'params': {'request': request, 'config': config},
        };
        final rpcFirst = await _rpc(headless!, rpcDb, root, 'rpc-initial', [
          direct,
          {'method': 'workspace_command', 'params': jobGet},
          {'method': 'workspace_command', 'params': courseQuery},
        ]);
        expect(rpcFirst[0]['error'], isNull);
        expect(rpcFirst[0]['result'], result);
        expect(rpcFirst[1]['result']['state'], 'completed');
        expect(rpcFirst[1]['result']['result'], result);
        expect(rpcFirst[2]['result'], course);
        await text.delete();
        await audio.delete();
        expect(await File(config['model_path']!).exists(), isFalse);
        await native.openSession(dbPath: ffiDb);
        await native.configureServices(
          configJson: '{"profiles":[],"routes":{}}',
          secretsJson: '{}',
        );
        try {
          final replay = _map(await _query(submit));
          expect(replay['state'], 'completed');
          expect(replay['result'], result);
          expect(await _query(courseQuery), course);
          try {
            await _query(changed);
            fail('Same UUID with changed native model identity must conflict');
          } on AnyhowException catch (error) {
            ffiConflict = error.message.split('\n\nStack backtrace:\n').first;
            expect(ffiConflict, contains('conflict'));
          }
        } finally {
          await native.closeSession();
        }
        final rpcReopened = await _rpc(headless, rpcDb, root, 'rpc-reopened', [
          direct,
          {'method': 'workspace_command', 'params': courseQuery},
          {'method': 'workspace_command', 'params': changed},
        ]);
        expect(rpcReopened[0]['result'], result);
        expect(rpcReopened[1]['result'], course);
        expect(rpcReopened[2]['error']['message'], ffiConflict);
        expect(
          await Directory('${root.path}/jobs').exists(),
          isFalse,
          reason: 'Missing model must not enter decode/ORT/media preparation',
        );
        await File('${root.path}/proof.json').writeAsString(
          const JsonEncoder.withIndent('  ').convert({
            'status': 'passed',
            'ffi_database': ffiDb,
            'rpc_database': rpcDb,
            'request': request,
            'config': config,
            'result': result,
            'course': course,
            'rpc_initial': rpcFirst,
            'rpc_reopened': rpcReopened,
            'ffi_changed_model_conflict': ffiConflict,
            'original_inputs_deleted_before_replay': true,
            'scope': 'Actual integration DLL queue and independent headless native method; missing ONNX model preserves exact Unicode reading draft, null timing, no fake timed material; close/reopen replay without original inputs and changed-model UUID conflict. No Python, model inference, service configuration or external requests.',
          }),
        );
        // ignore: avoid_print
        print('NATIVE_TEXT_READING_PROOF|${root.path}');
      } finally {
        RustLib.dispose();
      }
    },
    skip: rootPath == null || dll == null || headless == null
        ? 'Explicit native integration binaries and private proof root required'
        : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
