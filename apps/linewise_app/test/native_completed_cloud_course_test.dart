import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

// Wire conversion only; deliberately retain absence of word-level evidence.
Map<String, dynamic> _word(echo.WordSpan w) => {
  'start_ms': w.startMs.toInt(),
  'end_ms': w.endMs.toInt(),
  'text': w.text,
  'confidence': w.confidence,
};
Map<String, dynamic> _subtitle(echo.Subtitle s) => {
  'lang': s.lang,
  'cues': [
    for (final c in s.cues)
      {
        'id': c.id.toInt(),
        'start_ms': c.startMs.toInt(),
        'end_ms': c.endMs.toInt(),
        if (c.endEstimated) 'end_estimated': true,
        'text': c.text,
        'words': c.words.map(_word).toList(),
      },
  ],
};
Map<String, dynamic> _material(native.Material m) => {
  'material_id': m.materialId,
  'source_hash': m.sourceHash,
  'processing_fingerprint': m.processingFingerprint,
  'raw': _subtitle(m.raw),
  'linear': _subtitle(m.linear),
  'sentences': [
    for (final s in m.sentences)
      {
        'id': s.id.toInt(),
        'first_cue_index': s.firstCueIndex,
        'last_cue_index': s.lastCueIndex,
        'start_ms': s.startMs.toInt(),
        'end_ms': s.endMs.toInt(),
        'raw_text': s.rawText,
        'words': s.words.map(_word).toList(),
        'fidelity': s.fidelity.name,
      },
  ],
};

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final root = Platform.environment['LINEWISE_CLOUD_INTEROP_ROOT'];
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  test(
    'completed real-cloud GUI course matches typed FFI and independent RPC without dispatch',
    () async {
      final source = Directory(root!);
      final owned = await source.createTemp('actual-');
      final original = File('${source.path}/source.sqlite');
      final originalBytes = await original.readAsBytes();
      final expected = jsonDecode(
        await File('${source.path}/expected-material.json').readAsString(),
      ) as Map;
      final mid = (await File(
        '${source.path}/material-id.txt',
      ).readAsString()).trim();
      final ffiDb = await original.copy('${owned.path}/ffi.sqlite');
      final rpcDb = await original.copy('${owned.path}/rpc.sqlite');
      final course = {
        'course': {'material_id': mid},
      };
      final export = {
        'export': {'material_id': mid},
      };
      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      late Map<String, dynamic> material;
      dynamic ffiCourse, ffiExport;
      try {
        await native.openSession(dbPath: ffiDb.path);
        final value = await native.getMaterial(materialId: mid);
        expect(value, isNotNull);
        material = _material(value!);
        expect(material, expected);
        expect(material['raw']['cues'], hasLength(2));
        expect(
          (material['raw']['cues'] as List).every(
            (c) => (c['words'] as List).isEmpty,
          ),
          isTrue,
        );
        ffiCourse = jsonDecode(
          await native.workspaceCommand(commandJson: jsonEncode(course)),
        );
        ffiExport = jsonDecode(
          await native.workspaceCommand(commandJson: jsonEncode(export)),
        );
      } finally {
        await native.closeSession();
        RustLib.dispose();
      }
      final script = File('${owned.path}/queries.jsonl');
      final queries = [
        {
          'jsonrpc': '2.0',
          'id': 1,
          'method': 'get_material',
          'params': {'material_id': mid},
        },
        {
          'jsonrpc': '2.0',
          'id': 2,
          'method': 'workspace_command',
          'params': course,
        },
        {
          'jsonrpc': '2.0',
          'id': 3,
          'method': 'workspace_command',
          'params': export,
        },
        {
          'jsonrpc': '2.0',
          'id': 4,
          'method': 'get_material',
          'params': {'material_id': 'missing'},
        },
      ];
      await script.writeAsString('${queries.map(jsonEncode).join('\n')}\n');
      final result = await Process.run(headless!, [
        '--db',
        rpcDb.path,
        '--script',
        script.path,
      ]);
      expect(result.exitCode, 0, reason: '${result.stderr}');
      final responses = (result.stdout as String)
          .trim()
          .split('\n')
          .map((s) => jsonDecode(s) as Map)
          .toList();
      expect(responses, hasLength(4));
      for (var i = 0; i < responses.length; i++) {
        expect(responses[i]['id'], i + 1);
        expect(responses[i]['error'], isNull);
      }
      expect(responses[0]['result'], material);
      expect(responses[1]['result'], ffiCourse);
      expect(responses[2]['result'], ffiExport);
      expect(responses[3]['result'], isNull);
      expect(await original.readAsBytes(), originalBytes);
      await File('${owned.path}/proof.json').writeAsString(
        jsonEncode({
          'status': 'passed',
          'material_id': mid,
          'typed_material': material,
          'course': ffiCourse,
          'export': ffiExport,
          'rpc_responses': responses,
          'source_backup_unchanged': true,
          'configuration_or_processing_commands_sent': false,
          'scope': 'Queries of two owned copies of an actual completed GUI course; no provider or model execution; cue-only timing retained.',
        }),
      );
      // ignore: avoid_print
      print('COMPLETED_CLOUD_INTEROP_PROOF|${owned.path}');
    },
    skip: root == null || dll == null || headless == null
        ? 'Explicit completed owned cloud fixture and native binaries required'
        : false,
  );
}
