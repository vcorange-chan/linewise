import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/echo.dart' as echo;
import 'package:linewise_app/src/rust/api/handshake.dart' as handshake;
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
Map<String, dynamic> _word(echo.WordSpan word) => {
  'start_ms': word.startMs.toInt(),
  'end_ms': word.endMs.toInt(),
  'text': word.text,
  'confidence': word.confidence,
};
Map<String, dynamic> _subtitle(echo.Subtitle subtitle) => {
  'lang': subtitle.lang,
  'cues': [
    for (final cue in subtitle.cues)
      {
        'id': cue.id.toInt(),
        'start_ms': cue.startMs.toInt(),
        'end_ms': cue.endMs.toInt(),
        if (cue.endEstimated) 'end_estimated': true,
        'text': cue.text,
        'words': cue.words.map(_word).toList(),
      },
  ],
};
Map<String, dynamic> _material(native.Material material) => {
  'material_id': material.materialId,
  'source_hash': material.sourceHash,
  'processing_fingerprint': material.processingFingerprint,
  'raw': _subtitle(material.raw),
  'linear': _subtitle(material.linear),
  'sentences': [
    for (final sentence in material.sentences)
      {
        'id': sentence.id.toInt(),
        'first_cue_index': sentence.firstCueIndex,
        'last_cue_index': sentence.lastCueIndex,
        'start_ms': sentence.startMs.toInt(),
        'end_ms': sentence.endMs.toInt(),
        'raw_text': sentence.rawText,
        'words': sentence.words.map(_word).toList(),
        'fidelity': sentence.fidelity.name,
      },
  ],
};

int _f32Bits(num value) {
  final bytes = ByteData(4)..setFloat32(0, value.toDouble(), Endian.little);
  return bytes.getUint32(0, Endian.little);
}

/// Compare the declared f32 field, not an arbitrary numeric tolerance. Every
/// other field, optional/missing key, source string and time remains exact.
Map<String, dynamic> _withConfidenceBits(
  Map<String, dynamic> original,
  List<Map<String, dynamic>> evidence,
  String transport,
) {
  final material = _map(jsonDecode(jsonEncode(original)));
  void words(List<dynamic> values, String path) {
    for (var i = 0; i < values.length; i++) {
      final word = _map(values[i]);
      expect(
        word.keys,
        unorderedEquals(['start_ms', 'end_ms', 'text', 'confidence']),
      );
      expect(word['confidence'], isA<num>());
      final value = word['confidence'] as num;
      expect(value.toDouble().isFinite, true);
      final bits = _f32Bits(value);
      evidence.add({
        'transport': transport,
        'path': '$path[$i].confidence',
        'original_numeric_value': value,
        'ieee754_binary32_bits': bits,
      });
      word['confidence'] = {'ieee754_binary32_bits': bits};
      values[i] = word;
    }
  }

  for (final track in ['raw', 'linear']) {
    final cues = material[track]['cues'] as List;
    for (var i = 0; i < cues.length; i++) {
      words(cues[i]['words'] as List, '$track.cues[$i].words');
    }
  }
  final sentences = material['sentences'] as List;
  for (var i = 0; i < sentences.length; i++) {
    words(sentences[i]['words'] as List, 'sentences[$i].words');
  }
  return material;
}

const _sqlite = r'''
import pathlib,sqlite3,json,hashlib,sys
p=pathlib.Path(sys.argv[1]).resolve()
digest=lambda b:hashlib.sha256(b).hexdigest()
c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True)
pending=c.execute("SELECT count(*) FROM processing_jobs WHERE state NOT IN ('completed','cancelled')").fetchone()[0]
assert pending==0, 'Source/copy must have no pending execution'
if len(sys.argv)>2:
 d=sqlite3.connect(sys.argv[2]);c.backup(d);d.close()
tables={}
for name in ['materials','tasks','task_dispatch','dispatch_attempt_audit','raw_responses','processing_jobs','processing_commands','file_commands']:
 rows=[]
 for row in c.execute('SELECT * FROM '+name):
  rows.append([{'blob_sha256':digest(x),'length':len(x)} if isinstance(x,bytes) else x for x in row])
 rows.sort(key=lambda r:json.dumps(r,sort_keys=True))
 tables[name]={'count':len(rows),'rows_sha256':digest(json.dumps(rows,sort_keys=True,separators=(',',':')).encode())}
raws=[]
for task,stored,data in c.execute('SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id'):
 assert digest(data)==stored
 raws.append({'task_id':task,'sha256':stored,'byte_length':len(data)})
materials=[{'material_id':row[0],'original_json_sha256':digest(row[1].encode()),'raw_words':sum(len(q['words']) for q in json.loads(row[1])['raw']['cues'])} for row in c.execute('SELECT material_id,json FROM materials ORDER BY material_id')]
values=[json.loads(row[0]) for row in c.execute('SELECT json FROM materials ORDER BY material_id')]
c.close()
print(json.dumps({'path':str(p),'database_sha256':digest(p.read_bytes()),'pending_jobs':pending,'business_tables':tables,'raw_receipts':raws,'materials':materials,'material_values':values}))
''';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final sourceDb = Platform.environment['LINEWISE_MATERIAL_SOURCE_DB'];
  final skip = [dll, headless, python, sourceDb].any((v) => v == null)
      ? 'Set current API3 native pair, Python and an explicitly completed saved-ASR database'
      : false;
  test(
    'saved real word evidence survives typed FFI/JSON RPC at exact f32 bits without any dispatch',
    () async {
      final parent = await Directory('build/native-material-evidence-contract')
          .absolute
          .create(recursive: true);
      final root = await parent.createTemp('actual-');
      Future<Map<String, dynamic>> inspect(String db, [String? copy]) async {
        final result = await Process.run(python!, ['-c', _sqlite, db, ?copy]);
        expect(result.exitCode, 0, reason: '${result.stderr}');
        return _map(jsonDecode(result.stdout as String));
      }

      final ffiDir = await Directory('${root.path}/ffi').create();
      final rpcDir = await Directory('${root.path}/rpc').create();
      final ffiDb = '${ffiDir.path}/state.sqlite';
      final rpcDb = '${rpcDir.path}/state.sqlite';
      final original = await inspect(sourceDb!, ffiDb);
      expect(await inspect(sourceDb, rpcDb), original);
      expect(original['materials'], hasLength(1));
      expect(original['materials'][0]['raw_words'], greaterThan(0));
      final id = original['materials'][0]['material_id'] as String;
      final ffiBefore = await inspect(ffiDb);
      final rpcBefore = await inspect(rpcDb);
      expect(ffiBefore['business_tables'], original['business_tables']);
      expect(rpcBefore['business_tables'], original['business_tables']);

      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      late Map<String, dynamic> ffiMaterial;
      dynamic missingFfi;
      try {
        final version = await handshake.init(
          req: handshake.InitRequest(apiVersion: 3),
        );
        expect(version.apiVersion, 3);
        await native.openSession(dbPath: ffiDb);
        // No configure/prepare/submit/import calls: the runtime is suspended and
        // this complete material is a pure read of an owned database copy.
        final material = await native.getMaterial(materialId: id);
        expect(material, isNotNull);
        ffiMaterial = _material(material!);
        missingFfi = await native.getMaterial(materialId: 'missing-material');
        expect(missingFfi, isNull);
      } finally {
        await native.closeSession();
        RustLib.dispose();
      }
      final script = await File('${rpcDir.path}/query.jsonl').writeAsString(
        [
          {
            'jsonrpc': '2.0',
            'id': 1,
            'method': 'get_material',
            'params': {'material_id': id},
          },
          {
            'jsonrpc': '2.0',
            'id': 2,
            'method': 'get_material',
            'params': {'material_id': 'missing-material'},
          },
        ].map(jsonEncode).join('\n'),
      );
      final rpc = await Process.run(headless!, [
        '--db',
        rpcDb,
        '--script',
        script.path,
      ]);
      expect(rpc.exitCode, 0, reason: '${rpc.stderr}');
      final stdout = rpc.stdout as String;
      await File('${rpcDir.path}/original-stdout.jsonl').writeAsString(stdout);
      await File('${rpcDir.path}/original-stderr.txt')
          .writeAsString(rpc.stderr as String);
      final replies = const LineSplitter()
          .convert(stdout)
          .map((line) => _map(jsonDecode(line)))
          .toList();
      expect(replies, hasLength(2));
      expect(replies[0]['error'], isNull);
      expect(replies[0]['id'], 1);
      expect(replies[1]['id'], 2);
      expect(
        replies[1].containsKey('result'),
        true,
        reason: 'A missing material is explicit null, not a missing key.',
      );
      expect(replies[1]['result'], missingFfi);
      final rpcMaterial = _map(replies[0]['result']);
      final floats = <Map<String, dynamic>>[];
      final ffiNormalized = _withConfidenceBits(
        ffiMaterial,
        floats,
        'typed_ffi',
      );
      final rpcNormalized = _withConfidenceBits(
        rpcMaterial,
        floats,
        'json_rpc',
      );
      expect(ffiNormalized, rpcNormalized);
      final storedNormalized = _withConfidenceBits(
        _map(original['material_values'][0]),
        floats,
        'stored_json',
      );
      expect(storedNormalized, ffiNormalized);
      final ffiFloats = floats
          .where((v) => v['transport'] == 'typed_ffi')
          .toList();
      final rpcFloats = floats
          .where((v) => v['transport'] == 'json_rpc')
          .toList();
      final storedFloats = floats
          .where((v) => v['transport'] == 'stored_json')
          .toList();
      expect(ffiFloats.length, greaterThan(0));
      expect(ffiFloats.length, rpcFloats.length);
      expect(ffiFloats.length, storedFloats.length);
      var decimalWideningDifferences = 0;
      var storedDecimalDifferences = 0;
      for (var i = 0; i < ffiFloats.length; i++) {
        expect(ffiFloats[i]['path'], rpcFloats[i]['path']);
        expect(
          ffiFloats[i]['ieee754_binary32_bits'],
          rpcFloats[i]['ieee754_binary32_bits'],
        );
        if (ffiFloats[i]['original_numeric_value'] !=
            rpcFloats[i]['original_numeric_value']) {
          decimalWideningDifferences++;
        }
        expect(storedFloats[i]['path'], ffiFloats[i]['path']);
        expect(
          storedFloats[i]['ieee754_binary32_bits'],
          ffiFloats[i]['ieee754_binary32_bits'],
        );
        if (storedFloats[i]['original_numeric_value'] !=
            ffiFloats[i]['original_numeric_value']) {
          storedDecimalDifferences++;
        }
      }
      expect(
        storedDecimalDifferences,
        greaterThan(0),
        reason: 'Stored core JSON exercises short f32 decimal versus widened transport double, not only exact integers.',
      );

      final ffiAfter = await inspect(ffiDb);
      final rpcAfter = await inspect(rpcDb);
      final originalAfter = await inspect(sourceDb);
      expect(
        originalAfter,
        original,
        reason: 'The original database and all raw evidence are unchanged.',
      );
      for (final after in [ffiAfter, rpcAfter]) {
        expect(after['business_tables'], original['business_tables']);
        expect(after['raw_receipts'], original['raw_receipts']);
        expect(after['materials'], original['materials']);
        expect(after['pending_jobs'], 0);
      }
      await File('${root.path}/evidence.json').writeAsString(
        const JsonEncoder.withIndent('  ').convert({
          'dll': dll,
          'headless': headless,
          'original_before': original,
          'original_after': originalAfter,
          'ffi_before': ffiBefore,
          'ffi_after': ffiAfter,
          'rpc_before': rpcBefore,
          'rpc_after': rpcAfter,
          'ffi_original_material': ffiMaterial,
          'rpc_original_material': rpcMaterial,
          'ffi_missing': missingFfi,
          'rpc_missing_response': replies[1],
          'confidence_evidence': floats,
          'compared_word_occurrences_per_transport': ffiFloats.length,
          'decimal_widening_differences': decimalWideningDifferences,
          'stored_short_decimal_differences': storedDecimalDifferences,
          'comparison': 'Only declared confidence:f32 is compared by actual IEEE754 binary32 bits; all other Material fields compare exactly.',
          'limits': [
            'Saved completed real ASR evidence only; no new inference, semantic quality, HTTP, native call or Release acceptance claimed.',
            'Full original materials remain in ignored build evidence; commit summaries must contain hashes/metadata only.',
          ],
        }),
      );
      // ignore: avoid_print
      print('MATERIAL_EVIDENCE_PROOF|${root.path}');
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 1)),
  );
}
