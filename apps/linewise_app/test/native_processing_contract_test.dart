import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _time = 1700000000123;
const _ref = 'LINEWISE_PROCESSING_CONTRACT_FIXTURE';
const _key = 'synthetic-loopback-only';
String _uuid(int n) =>
    '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
Map<String, dynamic> _result(native.CommandResult result) => {
  'material_id': result.materialId,
  'sentence_count': result.sentenceCount.toInt(),
};
String _businessMessage(String original) {
  const marker = '\n\nStack backtrace:\n';
  final offset = original.indexOf(marker);
  return offset < 0 ? original : original.substring(0, offset);
}

/// A real loopback transport fixture, not a semantic/model quality oracle.
class _SemanticFixture {
  _SemanticFixture(this.server) {
    server.listen((request) async {
      try {
        final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
        final input = _map(
          jsonDecode(wire['messages'][1]['content'] as String),
        );
        final operation = input['operation'] as String;
        calls.add({'path': request.uri.path, 'wire': wire, 'input': input});
        dynamic response;
        switch (operation) {
          case 'group_fragments':
            response = input['mode'] == 'untimed_text'
                ? {
                    'sentences': [input['text']],
                  }
                : input['mode'] == 'grouping_seam'
                ? {'decision': 'keep'}
                : {
                    'groups': [
                      for (var i = 0; i < (input['cues'] as List).length; i++)
                        [i],
                    ],
                  };
          case 'rewrite_sentence':
            final text = input['sentence']['raw_text'] as String;
            final strip = text.startsWith('[music]');
            response = {
              'schema_version': 2,
              'ops': [
                if (strip)
                  {
                    'op': 'strip',
                    'src_span': {'start': 0, 'end': 7},
                    'new_text': null,
                    'ts': null,
                    'grounded': null,
                    'reason': 'non_speech',
                  },
                {
                  'op': 'keep',
                  'src_span': {
                    'start': strip ? 7 : 0,
                    'end': text.runes.length,
                  },
                  'new_text': null,
                  'ts': null,
                  'grounded': null,
                  'reason': null,
                },
              ],
            };
          case 'verify_equivalence':
            response = {'verdict': 'pass'};
          case 'translate':
            response = {'translation': '明确标注的本机协议测试译文。'};
          default:
            throw StateError('Unexpected business operation $operation');
        }
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': jsonEncode(response)},
              },
            ],
          }),
        );
        await request.response.close();
      } catch (error, stack) {
        errors.add('$error\n$stack');
        request.response.statusCode = 500;
        await request.response.close();
      }
    });
  }
  final HttpServer server;
  final calls = <Map<String, dynamic>>[];
  final errors = <String>[];
  Map<String, dynamic> get config => {
    'profiles': [
      for (final id in ['primary', 'independent'])
        {
          'id': id,
          'endpoint': 'http://127.0.0.1:${server.port}/$id/chat/completions',
          'model': 'explicit-$id-protocol-fixture',
          'credential_ref': _ref,
          'timeout_ms': 10000,
        },
    ],
    'routes': {
      'group_fragments': 'primary',
      'rewrite_sentence': 'primary',
      'verify_equivalence': 'independent',
      'translate': 'primary',
    },
  };
}

class _Rpc {
  _Rpc(this.process) {
    process.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen((line) {
          final response = _map(jsonDecode(line));
          pending.remove(response['id'])!.complete(response);
        });
    process.stderr.transform(utf8.decoder).listen(diagnostics.write);
  }
  final Process process;
  final diagnostics = StringBuffer();
  final pending = <int, Completer<Map<String, dynamic>>>{};
  var serial = 0;
  Future<void>? _closing;
  Future<Map<String, dynamic>> raw(String method, dynamic params) async {
    final id = ++serial;
    final done = Completer<Map<String, dynamic>>();
    pending[id] = done;
    process.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': method,
        'params': params,
      }),
    );
    await process.stdin.flush();
    return done.future.timeout(const Duration(seconds: 30));
  }

  Future<dynamic> call(String method, dynamic params) async {
    final response = await raw(method, params);
    expect(response['error'], isNull, reason: jsonEncode(response));
    return response['result'];
  }

  Future<dynamic> query(Map<String, dynamic> command) =>
      call('workspace_command', command);
  Future<void> close() => _closing ??= _close();

  Future<void> _close() async {
    var exited = false;
    try {
      await process.stdin.close();
      final code = await process.exitCode.timeout(const Duration(seconds: 30));
      exited = true;
      expect(code, 0, reason: diagnostics.toString());
      expect(pending, isEmpty);
    } finally {
      if (!exited) {
        process.kill();
        await process.exitCode.timeout(const Duration(seconds: 5));
      }
    }
  }
}

Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

Future<Map<String, dynamic>> _settled(
  String key, {
  Future<dynamic> Function(Map<String, dynamic>)? query,
}) async {
  final deadline = DateTime.now().add(const Duration(seconds: 30));
  while (true) {
    final job = _map(
      await (query ?? _query)({
        'queue_get': {'request_id': key},
      }),
    );
    if (![
      'queued',
      'active',
      'restoring',
      'cancelling',
    ].contains(job['state'])) {
      return job;
    }
    if (DateTime.now().isAfter(deadline)) {
      throw StateError('Queue did not settle: $job');
    }
    await Future<void>.delayed(const Duration(milliseconds: 20));
  }
}

Future<File> _wav(Directory folder) async {
  const size = 16000 * 2 * 2;
  final data = ByteData(44 + size);
  void tag(int offset, String text) {
    for (var i = 0; i < text.length; i++) {
      data.setUint8(offset + i, text.codeUnitAt(i));
    }
  }

  tag(0, 'RIFF');
  data.setUint32(4, 36 + size, Endian.little);
  tag(8, 'WAVE');
  tag(12, 'fmt ');
  data.setUint32(16, 16, Endian.little);
  data.setUint16(20, 1, Endian.little);
  data.setUint16(22, 1, Endian.little);
  data.setUint32(24, 16000, Endian.little);
  data.setUint32(28, 32000, Endian.little);
  data.setUint16(32, 2, Endian.little);
  data.setUint16(34, 16, Endian.little);
  tag(36, 'data');
  data.setUint32(40, size, Endian.little);
  return File('${folder.path}/two-second-pcm.wav')
      .writeAsBytes(data.buffer.asUint8List());
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final skip = dll == null || headless == null || python == null
      ? 'Set fixed DLL/headless/Python paths for actual processing entry contracts'
      : false;
  late _SemanticFixture fixture;
  late Directory suite;
  late File config;
  final evidence = <Map<String, dynamic>>[];
  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory('build/native-processing-contract').absolute
        .create(recursive: true);
    suite = await suite.createTemp('actual-');
    fixture = _SemanticFixture(
      await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
    );
    config = await File('${suite.path}/services.json')
        .writeAsString(jsonEncode(fixture.config));
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await fixture.server.close(force: true);
    await File('${suite.path}/evidence.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({
        'dll': dll,
        'headless': headless,
        'cases': evidence,
        'http_receipts': fixture.calls,
        'fixture_errors': fixture.errors,
        'limits': [
          'Loopback semantic responses are protocol fixtures, not semantic quality evidence.',
          'Saved ASR import does not run a model. Audio preflight failures do not prove inference success.',
        ],
      }),
    );
    expect(fixture.errors, isEmpty);
    // Actual DBs, raw errors, timestamps and receipts intentionally remain inspectable.
    // ignore: avoid_print
    print('PROCESSING_CONTRACT_PROOF|${suite.path}');
  });
  Future<Directory> folder(String name) =>
      Directory('${suite.path}/$name').create();
  Future<void> open(Directory folder) async {
    await native.openSession(dbPath: '${folder.path}/state.sqlite');
    // An assertion or configuration error must not leak the global FFI owner
    // into the next fixture. Explicit closes below keep their earlier timing.
    addTearDown(native.closeSession);
    await native.configureServices(
      configJson: jsonEncode(fixture.config),
      secretsJson: jsonEncode({_ref: _key}),
    );
  }

  Future<_Rpc> rpc(Directory folder) async {
    final entry = _Rpc(
      await Process.start(
        headless!,
        ['--db', '${folder.path}/state.sqlite', '--config', config.path],
        environment: {_ref: _key},
      ),
    );
    addTearDown(entry.close);
    return entry;
  }

  Future<dynamic> oracle(Directory folder) async {
    final result = await Process.run(python!, [
      '-c',
      r'''
import sqlite3,json,sys,hashlib,pathlib
p=pathlib.Path(sys.argv[1]); c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True)
tables={r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table'")}
out={'db_sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'tables':{}}
for name in ['processing_jobs','processing_commands','tasks','task_dispatch','dispatch_attempt_audit','checkpoints','raw_responses','materials','file_commands']:
 assert name in tables, 'Missing actual storage table: '+name
 out['tables'][name]=c.execute('SELECT count(*) FROM '+name).fetchone()[0]
out['raw_receipts']=[{'task_id':r[0],'hash':r[1],'byte_length':r[2]} for r in c.execute('SELECT task_id,hash,length(bytes) FROM raw_responses ORDER BY task_id')]
out['checkpoints']=[{'task_id':r[0],'ordinal':r[1],'original_json':r[2]} for r in c.execute('SELECT task_id,ordinal,json FROM checkpoints ORDER BY task_id,ordinal')]
out['native_stages']=[]
for (stored,) in c.execute('SELECT record FROM native_stages ORDER BY stage_id'):
 record=json.loads(stored)
 out['native_stages'].append({'request_id':record['key']['request_id'],'state':record['state'],'kind':record['request']['operation']['kind'],'stop_matches_key':record.get('stop',{}).get('key')==record['key'],'has_artifact':record.get('artifact') is not None})
c.close(); print(json.dumps(out))
''',
      '${folder.path}/state.sqlite',
    ]);
    expect(result.exitCode, 0, reason: '${result.stderr}');
    return jsonDecode(result.stdout as String);
  }

  Future<dynamic> compareAssets(dynamic ffiAssets, dynamic rpcAssets) async {
    final inspected = await Process.run(python!, [
      '-c',
      r'''
import json,sys,pathlib,hashlib,wave
out=[]
for assets in json.loads(sys.argv[1]):
 files={}
 for field,count in [('raw_audio_path','source_pcm_samples'),('clean_audio_path','rendered_pcm_samples')]:
  p=pathlib.Path(assets[field]); s=p.stat()
  with wave.open(str(p),'rb') as w:
   wav={'frames':w.getnframes(),'sample_rate_hz':w.getframerate(),'channels':w.getnchannels(),'sample_width_bytes':w.getsampwidth()}
  assert wav['frames']==assets['contract'][count]
  assert wav['sample_rate_hz']==assets['contract']['sample_rate_hz']
  assert wav['channels']==1 and wav['sample_width_bytes']==2
  digest=hashlib.sha256(p.read_bytes()).hexdigest()
  if field=='clean_audio_path': assert digest==assets['rendered_sha256']
  files[field]={'path':str(p),'file_identity':f'{s.st_dev:x}:{s.st_ino:x}','sha256':digest,'byte_length':s.st_size,'wav':wav}
 out.append(files)
print(json.dumps(out))
''',
      jsonEncode([ffiAssets, rpcAssets]),
    ]);
    expect(inspected.exitCode, 0, reason: '${inspected.stderr}');
    final files = jsonDecode(inspected.stdout as String) as List;
    final left = _map(ffiAssets);
    final right = _map(rpcAssets);
    for (final field in ['raw_audio_path', 'clean_audio_path']) {
      // Preserve actual paths and distinct allocated objects in evidence;
      // compare their complete bytes and independently inspected WAV contract.
      expect(
        files[0][field]['file_identity'],
        isNot(files[1][field]['file_identity']),
      );
      left[field] = _map(files[0][field])
        ..remove('path')
        ..remove('file_identity');
      right[field] = _map(files[1][field])
        ..remove('path')
        ..remove('file_identity');
    }
    expect(
      left,
      right,
      reason: 'Every Assets field must match; only physical output file allocations differ.',
    );
    return {
      'ffi_files': files[0],
      'rpc_files': files[1],
      'full_structure_with_file_correspondence': left,
    };
  }

  Map<String, dynamic> submit(Map<String, dynamic> command) => {
    'queue_submit': {'command': command, 'now_ms': _time},
  };

  test(
    'direct subtitle, preparation and PCM attachment replay through actual RPC and queue',
    () async {
      final root = await folder('subtitle-prepare-attach');
      const text =
          '[music] this is the original sentence with enough ordinary words today.';
      final bytes = utf8.encode('1\n00:00:00,000 --> 00:00:02,000\n$text\n');
      final request = {
        'idempotency_key': _uuid(2001),
        'source': bytes,
        'format': 'srt',
        'language': 'en',
        'media_duration_ms': null,
      };
      await File('${root.path}/request-before-send.json')
          .writeAsString(jsonEncode(request));
      await open(root);
      final imported = _result(
        await native.processSubtitle(
          request: native.ProcessSubtitleRequest(
            idempotencyKey: _uuid(2001),
            source: Uint8List.fromList(bytes),
            format: native.SubtitleFormat.srt,
            language: 'en',
          ),
          nowMs: PlatformInt64Util.from(_time),
        ),
      );
      final preparedRequest = {
        'request_id': _uuid(2002),
        'material_id': imported['material_id'],
        'target_language': 'zh',
      };
      final prepared = jsonDecode(
        await native.prepareCourse(
          requestJson: jsonEncode(preparedRequest),
          nowMs: PlatformInt64Util.from(_time),
        ),
      );
      expect(prepared['sentences'][0]['translation'], '明确标注的本机协议测试译文。');
      expect(prepared['sentences'][0]['raw_text'], text);
      expect(prepared['sentences'][0]['clean_text'], text);
      expect(
        prepared['sentences'][0]['fallback_reason'],
        isA<String>().having(
          (reason) => reason.isNotEmpty,
          'non-empty',
          isTrue,
        ),
      );
      final wav = await _wav(root);
      final attach = {
        'request_id': _uuid(2003),
        'material_id': imported['material_id'],
        'source_path': wav.path,
        'workspace_dir': root.path,
      };
      final assets = jsonDecode(
        await native.attachAudio(
          requestJson: jsonEncode(attach),
          // Media writes retain the existing finite replay window. Do not
          // fabricate a years-old clock then call a live-time legacy method.
          nowMs: PlatformInt64Util.from(DateTime.now().millisecondsSinceEpoch),
        ),
      );
      final originalJob = await _settled(_uuid(2001));
      final originalPrepared = await _settled(_uuid(2002));
      expect(originalJob['created_at_ms'], _time);
      await native.closeSession();
      final count = fixture.calls.length;
      final entry = await rpc(root);
      try {
        expect(await entry.call('process_subtitle', request), imported);
        expect(
          await entry.query(
            submit({
              'subtitle': {'request': request},
            }),
          ),
          originalJob,
        );
        expect(await entry.call('prepare_course', preparedRequest), prepared);
        expect(
          await entry.query(
            submit({
              'prepare': {'request': preparedRequest},
            }),
          ),
          originalPrepared,
        );
        expect(await entry.call('attach_audio', attach), assets);
        expect(
          await entry.query({
            'course': {'material_id': imported['material_id']},
          }),
          prepared,
        );
      } finally {
        await entry.close();
      }
      expect(fixture.calls.length, count);
      expect(
        fixture.calls.map((c) => c['input']['operation']).toList(),
        ['group_fragments', 'rewrite_sentence', 'translate'],
        reason:
            'Strip is outside automatic cleanup permissions; retain the '
            'source and translate it without sending edit verification.',
      );
      final independentRoot = await Directory('${root.path}/independent-rpc')
          .create();
      final independent = await rpc(independentRoot);
      late dynamic independentImport;
      late dynamic independentPrepare;
      late dynamic independentAssets;
      late dynamic independentJob;
      late dynamic fileCorrespondence;
      try {
        independentImport = await independent.call('process_subtitle', request);
        independentPrepare = await independent.call(
          'prepare_course',
          preparedRequest,
        );
        independentAssets = await independent.call('attach_audio', attach);
        independentJob = await independent.query({
          'queue_get': {'request_id': _uuid(2001)},
        });
        expect(independentImport, imported);
        expect(independentPrepare, prepared);
        fileCorrespondence = await compareAssets(assets, independentAssets);
        // Legacy RPC supplies its own clock. Preserve the original value.
        expect(independentJob['created_at_ms'], greaterThan(_time));
      } finally {
        await independent.close();
      }
      expect(fixture.calls.length, count * 2);
      expect(
        fixture.calls.take(count).map((c) => c['input']).toList(),
        fixture.calls.skip(count).map((c) => c['input']).toList(),
      );
      evidence.add({
        'case': 'subtitle-prepare-attach',
        'original_import': imported,
        'original_prepare': prepared,
        'original_job': originalJob,
        'original_prepared_job': originalPrepared,
        'assets': assets,
        'http_before_replay': count,
        'independent_assets_file_correspondence': fileCorrespondence,
        'independent_rpc': {
          'import': independentImport,
          'prepared': independentPrepare,
          'assets': independentAssets,
          'job': independentJob,
          'oracle': await oracle(independentRoot),
        },
        'oracle': await oracle(root),
      });
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );

  test(
    'TXT file direct/legacy replay and distinct memory Text both persist real reading drafts',
    () async {
      final root = await folder('text-file');
      final source = await File('${root.path}/source.txt')
          .writeAsString('完整原文 preserved exactly.');
      final request = {
        'idempotency_key': _uuid(2011),
        'source_path': source.path,
        'language': 'en',
        'audio_path': null,
      };
      await open(root);
      final imported = _result(
        await native.processText(
          requestJson: jsonEncode(request),
          nowMs: PlatformInt64Util.from(_time),
        ),
      );
      final course = await _query({
        'course': {'material_id': imported['material_id']},
      });
      expect(course['reading_only'], true);
      expect(course['sentences'][0]['start_ms'], isNull);
      final original = await _settled(_uuid(2011));
      await native.closeSession();
      final count = fixture.calls.length;
      final memory = {
        'idempotency_key': _uuid(2012),
        'source': utf8.encode('Different in-memory text.'),
        'language': 'en',
        'audio_path': null,
        'audio_hash': null,
        'audio_duration_ms': null,
      };
      late dynamic memoryJob;
      final entry = await rpc(root);
      try {
        expect(
          await entry.call('process_text_file', {
            'request': request,
            'config': null,
          }),
          imported,
        );
        expect(
          await entry.query(
            submit({
              'text_file': {'request': request, 'config': null},
            }),
          ),
          original,
        );
        expect(
          await entry.query({
            'course': {'material_id': imported['material_id']},
          }),
          course,
        );
        final result = await entry.call('process_text', memory);
        final saved = await entry.query({
          'queue_get': {'request_id': _uuid(2012)},
        });
        memoryJob = saved;
        expect(
          await entry.query(
            submit({
              'text': {'request': memory},
            }),
          ),
          saved,
        );
        final view = await entry.query({
          'course': {'material_id': result['material_id']},
        });
        expect(view['reading_only'], true);
        evidence.add({
          'case': 'text-memory',
          'original_result': result,
          'job': saved,
          'course': view,
        });
      } finally {
        await entry.close();
      }
      await open(root);
      try {
        expect(
          await _query(
            submit({
              'text': {'request': memory},
            }),
          ),
          memoryJob,
        );
      } finally {
        await native.closeSession();
      }
      expect(
        fixture.calls.length,
        count,
        reason: 'Missing audio produces genuine reading drafts without a semantic call.',
      );
      final independentRoot = await Directory('${root.path}/independent-rpc')
          .create();
      final independent = await rpc(independentRoot);
      late dynamic independentResult;
      late dynamic independentJob;
      try {
        independentResult = await independent.call('process_text_file', {
          'request': request,
          'config': null,
        });
        independentJob = await independent.query({
          'queue_get': {'request_id': _uuid(2011)},
        });
        expect(independentResult, imported);
        expect(
          await independent.query({
            'course': {'material_id': imported['material_id']},
          }),
          course,
        );
      } finally {
        await independent.close();
      }
      evidence.add({
        'case': 'text-file',
        'original_result': imported,
        'job': original,
        'course': course,
        'independent_rpc': {
          'result': independentResult,
          'job': independentJob,
          'oracle': await oracle(independentRoot),
        },
        'oracle': await oracle(root),
      });
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );

  final savedRaw = Platform.environment['LINEWISE_SAVED_ASR_RAW'];
  final savedPcm = Platform.environment['LINEWISE_SAVED_ASR_PCM'];
  final savedModel = Platform.environment['LINEWISE_SAVED_ASR_MODEL'];
  test(
    'actual saved Whisper raw imports via direct FFI then RPC and queue without rerunning a model',
    () async {
      final root = await folder('saved-transcript');
      final request = {
        'idempotency_key': _uuid(2021),
        'pcm_path': savedPcm,
        'source_path': null,
        'language': 'en',
        'raw_response_path': savedRaw,
        'model_path': savedModel,
      };
      await File('${root.path}/request-before-send.json')
          .writeAsString(jsonEncode(request));
      await open(root);
      final imported = _result(
        await native.importLocalTranscript(
          requestJson: jsonEncode(request),
          nowMs: PlatformInt64Util.from(_time),
        ),
      );
      final original = await _settled(_uuid(2021));
      final course = await _query({
        'course': {'material_id': imported['material_id']},
      });
      expect(course['reading_only'], false);
      expect((course['sentences'] as List).length, greaterThan(0));
      await native.closeSession();
      final count = fixture.calls.length;
      final entry = await rpc(root);
      try {
        expect(await entry.call('import_local_transcript', request), imported);
        expect(
          await entry.query(
            submit({
              'local_transcript': {'request': request},
            }),
          ),
          original,
        );
        expect(
          await entry.query({
            'course': {'material_id': imported['material_id']},
          }),
          course,
        );
      } finally {
        await entry.close();
      }
      expect(fixture.calls.length, count);
      final independentRoot = await Directory('${root.path}/independent-rpc')
          .create();
      final independent = await rpc(independentRoot);
      late dynamic independentResult;
      late dynamic independentJob;
      try {
        independentResult = await independent.call(
          'import_local_transcript',
          request,
        );
        independentJob = await independent.query({
          'queue_get': {'request_id': _uuid(2021)},
        });
        expect(independentResult, imported);
        expect(
          await independent.query({
            'course': {'material_id': imported['material_id']},
          }),
          course,
        );
      } finally {
        await independent.close();
      }
      evidence.add({
        'case': 'saved-transcript-no-inference',
        'input': request,
        'result': imported,
        'job': original,
        'course': course,
        'independent_rpc': {
          'result': independentResult,
          'job': independentJob,
          'oracle': await oracle(independentRoot),
        },
        'oracle': await oracle(root),
      });
    },
    skip: skip != false
        ? skip
        : savedRaw == null || savedPcm == null || savedModel == null
        ? 'Explicit already-generated real raw/PCM/model required; never silently substitute a mock.'
        : false,
    timeout: const Timeout(Duration(minutes: 2)),
  );

  for (final variant in ['audio_source', 'audio_pcm', 'native_audio_source']) {
    test(
      '$variant: real unsupported/missing-environment rejection persists and never starts a model',
      () async {
        final root = await folder(variant);
        final wav = await _wav(root);
        final id = _uuid(
          2030 +
              [
                'audio_source',
                'audio_pcm',
                'native_audio_source',
              ].indexOf(variant),
        );
        final request = {
          'idempotency_key': id,
          'pcm_path': wav.path,
          'language': 'en',
        };
        final config = variant == 'native_audio_source'
            ? {
                'model_path': '${root.path}/intentionally-uninstalled.pt',
                'job_root': '${root.path}/jobs',
              }
            : {
                'executable':
                    '${root.path}/intentionally-uninstalled/whisper.exe',
                'ffmpeg': '${root.path}/unused-ffmpeg.exe',
                'ffprobe_path': null,
                'model_dir': '${root.path}/missing-model',
                'model': 'small',
                'job_root': '${root.path}/jobs',
              };
        await File('${root.path}/request-before-send.json')
            .writeAsString(jsonEncode({'request': request, 'config': config}));
        await open(root);
        String? originalError;
        if (variant == 'audio_source') {
          try {
            await native.processAudio(
              requestJson: jsonEncode(request),
              whisperConfigJson: jsonEncode(config),
              nowMs: PlatformInt64Util.from(_time),
            );
            fail('Missing explicitly configured runtime must fail.');
          } on AnyhowException catch (error) {
            originalError = error.message;
          }
        } else {
          await _query(
            submit({
              variant: {'request': request, 'config': config},
            }),
          );
        }
        final rejected = await _settled(id);
        final unsupportedNativeDecode = variant == 'native_audio_source';
        // Windows now has its CTC native platform. This Android-style Decode
        // operation is rejected by that Align-only port with an actual stop
        // receipt; the typed Invalid result uses the shared manual code.
        expect(
          rejected['state'],
          unsupportedNativeDecode ? 'needs_manual' : 'awaiting_retry',
        );
        expect(
          rejected['failure']['kind'],
          unsupportedNativeDecode ? 'manual' : 'retryable',
        );
        expect(
          rejected['failure']['code'],
          unsupportedNativeDecode
              ? 'processing_requires_review'
              : 'provider_not_sent',
        );
        await native.closeSession();
        final count = fixture.calls.length;
        final entry = await rpc(root);
        try {
          expect(
            await entry.query(
              submit({
                variant: {'request': request, 'config': config},
              }),
            ),
            rejected,
          );
          if (variant == 'audio_source') {
            final failure = await entry.raw('process_audio', {
              'request': request,
              'config': config,
            });
            expect(failure['error'], isNotNull);
            expect(failure['error']['code'], -32000);
            expect(
              failure['error']['message'],
              _businessMessage(originalError!),
            );
            evidence.add({
              'case': 'audio-source-original-transport-errors',
              'ffi': originalError,
              'rpc': failure,
            });
          }
        } finally {
          await entry.close();
        }
        expect(fixture.calls.length, count);
        final stored = await oracle(root);
        expect(stored['tables']['processing_jobs'], 1);
        expect(
          stored['tables']['task_dispatch'],
          0,
          reason:
              'Queue admission exists, but no model send intent was written.',
        );
        expect(stored['tables']['raw_responses'], 0);
        if (unsupportedNativeDecode) {
          expect(stored['native_stages'], [
            {
              'request_id': id,
              'state': 'stopped',
              'kind': 'decode',
              'stop_matches_key': true,
              'has_artifact': false,
            },
          ]);
        }
        final independentRoot = await Directory('${root.path}/independent-rpc')
            .create();
        final independent = await rpc(independentRoot);
        late dynamic independentFailure;
        dynamic independentTransport;
        try {
          if (variant == 'audio_source') {
            independentTransport = await independent.raw('process_audio', {
              'request': request,
              'config': config,
            });
            expect(independentTransport['error']['code'], -32000);
            expect(
              independentTransport['error']['message'],
              _businessMessage(originalError!),
            );
          } else {
            await independent.query(
              submit({
                variant: {'request': request, 'config': config},
              }),
            );
          }
          independentFailure = await _settled(id, query: independent.query);
          expect(independentFailure['state'], rejected['state']);
          expect(independentFailure['failure'], rejected['failure']);
        } finally {
          await independent.close();
        }
        final independentStored = await oracle(independentRoot);
        expect(independentStored['tables']['task_dispatch'], 0);
        expect(independentStored['tables']['raw_responses'], 0);
        evidence.add({
          'case': variant,
          'request': request,
          'config': config,
          'rejection': rejected,
          'oracle': stored,
          'independent_rpc': {
            'job': independentFailure,
            'transport': independentTransport,
            'oracle': independentStored,
          },
        });
      },
      skip: skip,
      timeout: const Timeout(Duration(minutes: 1)),
    );
  }
}
