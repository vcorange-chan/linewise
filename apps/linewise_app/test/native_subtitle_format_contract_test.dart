import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _time = 1700000000321;
const _ref = 'LINEWISE_SUBTITLE_FORMAT_FIXTURE';
const _secret = 'synthetic-loopback-only';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
String _uuid(int n) =>
    '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
String _business(String original) {
  const marker = '\n\nStack backtrace:\n';
  final index = original.indexOf(marker);
  return index < 0 ? original : original.substring(0, index);
}

class _Sample {
  const _Sample(
    this.format,
    this.source,
    this.expected,
    this.invalid, {
    this.duration,
  });
  final native.SubtitleFormat format;
  final String source;
  final List<(int, int, String)> expected;
  final String invalid;
  final int? duration;
}

const _samples = [
  _Sample(
    native.SubtitleFormat.vtt,
    'WEBVTT\n\nNOTE hidden comment\nnever visible\n\nfirst\n'
        '00:00:00.000 --> 00:00:01.250\n'
        '<v 教师 张三><b>Hello &amp; 世界</b> <数学> <00:00:00.500>e&#769;</v>\n\n'
        '00:00:01.500 --> 00:00:03.000\n<c.math>literal &lt;b&gt;</c>\n',
    [(0, 1250, 'Hello & 世界 <数学> e\u0301'), (1500, 3000, 'literal <b>')],
    'WEBVTT\n\nNOTE only comment, no cues\n',
  ),
  _Sample(
    native.SubtitleFormat.ass,
    '[Script Info]\nTitle: fixture\n[Events]\nFormat: Start, End, Text\n'
        r'Dialogue: 0:00:00.00,0:00:01.25,{\i1}Hello{\i0}, world\Nsecond line'
        '\nComment: 0:00:00.00,0:00:01.00,ignored\n'
        r'Dialogue: 0:00:01.50,0:00:03.00,hard\hspace and literal <数学>'
        '\n',
    [
      (0, 1250, 'Hello, world\nsecond line'),
      (1500, 3000, 'hard space and literal <数学>'),
    ],
    '[Script Info]\nDialogue: 0:00:00.00,0:00:01.00,outside Events\n',
  ),
  _Sample(
    native.SubtitleFormat.lrc,
    '[ti:metadata ignored]\n[00:00.00][00:01.25]Sing <00:00.50>along\n'
        '[00:02.50]Last line',
    [
      (0, 1250, 'Sing along'),
      (1250, 2500, 'Sing along'),
      (2500, 4000, 'Last line'),
    ],
    '[ti:metadata only]\nno valid timestamp\n',
    duration: 4000,
  ),
];

Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final skip = dll == null || headless == null || python == null
      ? 'Set fixed native DLL/headless/Python paths for actual format import contracts'
      : false;
  late Directory suite;
  late HttpServer server;
  late File configFile;
  late Map<String, dynamic> config;
  final http = <Map<String, dynamic>>[];
  final failures = <String>[];
  final proofs = <Map<String, dynamic>>[];
  setUpAll(() async {
    if (skip != false) return;
    final parent = await Directory('build/native-subtitle-format-contract')
        .absolute
        .create(recursive: true);
    suite = await parent.createTemp('actual-');
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    config = {
      'profiles': [
        {
          'id': 'format-fixture',
          'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
          'model': 'explicit-format-protocol-fixture',
          'credential_ref': _ref,
          'timeout_ms': 10000,
        },
      ],
      'routes': {'group_fragments': 'format-fixture'},
    };
    configFile = await File('${suite.path}/services.json')
        .writeAsString(jsonEncode(config));
    server.listen((request) async {
      try {
        final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
        final input = _map(
          jsonDecode(wire['messages'][1]['content'] as String),
        );
        expect(input['operation'], 'group_fragments');
        expect(input['mode'], isNot('grouping_seam'));
        http.add({'wire': wire, 'input': input});
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {
                  'content': jsonEncode({
                    'groups': [
                      for (var i = 0; i < (input['cues'] as List).length; i++)
                        [i],
                    ],
                  }),
                },
              },
            ],
          }),
        );
        await request.response.close();
      } catch (error, stack) {
        failures.add('$error\n$stack');
        request.response.statusCode = 500;
        await request.response.close();
      }
    });
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await server.close(force: true);
    await File('${suite.path}/evidence.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({
        'dll': dll,
        'headless': headless,
        'cases': proofs,
        'http': http,
        'fixture_failures': failures,
        'limits': [
          'The semantic response is an explicit loopback protocol fixture, not model-quality evidence.',
          'No playback, forced alignment, ASR inference or human listening conclusion is claimed.',
        ],
      }),
    );
    expect(failures, isEmpty);
    // Keep original DBs, queue wall times, errors and raw responses for audit.
    // ignore: avoid_print
    print('SUBTITLE_FORMAT_PROOF|${suite.path}');
  });

  Future<void> open(Directory folder) async {
    await native.openSession(dbPath: '${folder.path}/state.sqlite');
    await native.configureServices(
      configJson: jsonEncode(config),
      secretsJson: jsonEncode({_ref: _secret}),
    );
  }

  Future<List<Map<String, dynamic>>> rpc(
    Directory folder,
    List<(String, dynamic)> calls,
    String label,
  ) async {
    final script = File('${folder.path}/$label.jsonl');
    await script.writeAsString(
      '${calls.indexed.map((entry) => jsonEncode({'jsonrpc': '2.0', 'id': entry.$1 + 1, 'method': entry.$2.$1, 'params': entry.$2.$2})).join('\n')}\n',
    );
    final result = await Process.run(
      headless!,
      [
        '--db',
        '${folder.path}/state.sqlite',
        '--config',
        configFile.path,
        '--script',
        script.path,
      ],
      environment: {_ref: _secret},
    );
    expect(result.exitCode, 0, reason: '${result.stderr}');
    await File('${folder.path}/$label.stdout.jsonl')
        .writeAsString(result.stdout as String);
    await File('${folder.path}/$label.stderr.txt')
        .writeAsString(result.stderr as String);
    final responses = const LineSplitter()
        .convert(result.stdout as String)
        .where((s) => s.isNotEmpty)
        .map((s) => _map(jsonDecode(s)))
        .toList();
    expect(responses.length, calls.length);
    for (var i = 0; i < responses.length; i++) {
      expect(responses[i]['id'], i + 1);
    }
    return responses;
  }

  Future<dynamic> oracle(Directory folder) async {
    final response = await Process.run(python!, [
      '-c',
      r'''
import sys,pathlib,json,hashlib,sqlite3
p=pathlib.Path(sys.argv[1]);c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True)
materials=[json.loads(r[0]) for r in c.execute('SELECT json FROM materials ORDER BY material_id')]
raws=[{'task_id':r[0],'sha256':r[1],'bytes':r[2]} for r in c.execute('SELECT task_id,hash,length(bytes) FROM raw_responses ORDER BY task_id')]
jobs=[{'request_id':r[0],'state':r[1],'revision':r[2],'generation':r[3],'created_at_ms':r[4]} for r in c.execute('SELECT request_id,state,revision,generation,created_at_ms FROM processing_jobs ORDER BY enqueue_seq')]
out={'database_sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'materials':materials,'raw_receipts':raws,'jobs':jobs,'dispatch_audit_count':c.execute('SELECT count(*) FROM dispatch_attempt_audit').fetchone()[0]}
c.close();print(json.dumps(out,ensure_ascii=False))
''',
      '${folder.path}/state.sqlite',
    ]);
    expect(response.exitCode, 0, reason: '${response.stderr}');
    return jsonDecode(response.stdout as String);
  }

  Future<Map<String, dynamic>> error(Future<dynamic> Function() call) async {
    try {
      await call();
    } on AnyhowException catch (e) {
      return {
        'transport': 'AnyhowException',
        'original_message': e.message,
        'business_message': _business(e.message),
      };
    }
    throw StateError('Expected a genuine import rejection');
  }

  void errorParity(dynamic ffi, dynamic rpc) {
    expect(rpc['code'], -32000);
    expect(rpc['message'], ffi['business_message']);
  }

  for (final (index, sample) in _samples.indexed) {
    test(
      '${sample.format.name}: actual FFI/RPC import, exact visible text/time, replay and error parity',
      () async {
        final root = await Directory('${suite.path}/${sample.format.name}')
            .create();
        final key = _uuid(3000 + index * 10);
        final invalidKey = _uuid(3001 + index * 10);
        final bytes = utf8.encode(sample.source);
        Map<String, dynamic> input(String id, List<int> source) => {
          'idempotency_key': id,
          'source': source,
          'format': sample.format.name,
          'language': 'en',
          'media_duration_ms': sample.duration,
        };
        native.ProcessSubtitleRequest dto(String id, List<int> source) =>
            native.ProcessSubtitleRequest(
              idempotencyKey: id,
              source: Uint8List.fromList(source),
              format: sample.format,
              language: 'en',
              mediaDurationMs: sample.duration == null
                  ? null
                  : BigInt.from(sample.duration!),
            );
        final request = input(key, bytes);
        final changed = input(
          key,
          utf8.encode('${sample.source}\nchanged source bytes'),
        );
        final invalid = input(invalidKey, utf8.encode(sample.invalid));
        await File('${root.path}/request-before-send.json')
            .writeAsString(jsonEncode(request));
        await open(root);
        final first = await native.processSubtitle(
          request: dto(key, bytes),
          nowMs: PlatformInt64Util.from(_time),
        );
        final result = {
          'material_id': first.materialId,
          'sentence_count': first.sentenceCount.toInt(),
        };
        expect(result['sentence_count'], sample.expected.length);
        final course = _map(
          await _query({
            'course': {'material_id': first.materialId},
          }),
        );
        expect(course['reading_only'], false);
        final sentences = course['sentences'] as List;
        expect(sentences.length, sample.expected.length);
        for (var n = 0; n < sentences.length; n++) {
          expect(sentences[n]['raw_text'], sample.expected[n].$3);
          expect(sentences[n]['clean_text'], sample.expected[n].$3);
          expect(sentences[n]['start_ms'], sample.expected[n].$1);
          expect(sentences[n]['end_ms'], sample.expected[n].$2);
        }
        final job = await _query({
          'queue_get': {'request_id': key},
        });
        expect(job['created_at_ms'], _time);
        final callsAfterFirst = http.length;
        expect(
          await native.processSubtitle(
            request: dto(key, bytes),
            nowMs: PlatformInt64Util.from(_time),
          ),
          first,
        );
        final conflict = await error(
          () => native.processSubtitle(
            request: dto(key, changed['source'] as List<int>),
            nowMs: PlatformInt64Util.from(_time),
          ),
        );
        final malformed = await error(
          () => native.processSubtitle(
            request: dto(invalidKey, invalid['source'] as List<int>),
            nowMs: PlatformInt64Util.from(_time),
          ),
        );
        await native.closeSession();
        final submit = {
          'queue_submit': {
            'command': {
              'subtitle': {'request': request},
            },
            'now_ms': _time,
          },
        };
        final replay = await rpc(root, [
          ('process_subtitle', request),
          ('workspace_command', submit),
          (
            'workspace_command',
            {
              'course': {'material_id': first.materialId},
            },
          ),
          ('process_subtitle', changed),
          ('process_subtitle', invalid),
        ], 'same-db-replay');
        expect(replay[0]['result'], result);
        expect(replay[1]['result'], job);
        expect(replay[2]['result'], course);
        errorParity(conflict, replay[3]['error']);
        errorParity(malformed, replay[4]['error']);
        expect(
          http.length,
          callsAfterFirst,
          reason:
              'Same UUID replays and rejected requests cannot dispatch again.',
        );

        final independent = await Directory('${root.path}/independent-rpc')
            .create();
        final independentResponses = await rpc(independent, [
          ('process_subtitle', request),
          (
            'workspace_command',
            {
              'queue_get': {'request_id': key},
            },
          ),
          (
            'workspace_command',
            {
              'course': {'material_id': first.materialId},
            },
          ),
          ('process_subtitle', request),
          ('workspace_command', submit),
          ('process_subtitle', changed),
          ('process_subtitle', invalid),
        ], 'first-dispatch');
        expect(independentResponses[0]['result'], result);
        expect(independentResponses[2]['result'], course);
        expect(independentResponses[3]['result'], result);
        expect(
          independentResponses[4]['result'],
          independentResponses[1]['result'],
        );
        expect(
          independentResponses[1]['result']['created_at_ms'],
          greaterThan(_time),
        );
        errorParity(conflict, independentResponses[5]['error']);
        errorParity(malformed, independentResponses[6]['error']);
        expect(http.length, callsAfterFirst + 1);
        expect(http[http.length - 2]['input'], http.last['input']);
        final ffiOracle = await oracle(root);
        final rpcOracle = await oracle(independent);
        expect(ffiOracle['materials'], rpcOracle['materials']);
        expect(ffiOracle['raw_receipts'], rpcOracle['raw_receipts']);
        expect(ffiOracle['raw_receipts'], hasLength(1));
        expect(
          ffiOracle['dispatch_audit_count'],
          rpcOracle['dispatch_audit_count'],
        );
        final rawCues = ffiOracle['materials'][0]['raw']['cues'] as List;
        expect(
          rawCues.map((c) => c['text']).toList(),
          sample.expected.map((c) => c.$3).toList(),
        );
        if (sample.format == native.SubtitleFormat.lrc) {
          expect(rawCues.last['end_ms'], 7500);
          expect(rawCues.last['end_estimated'], true);
          expect(
            sentences.last['end_ms'],
            4000,
            reason: 'Known media duration resolves derived tail without changing original raw.',
          );
        }
        proofs.add({
          'format': sample.format.name,
          'request': request,
          'expected_text_and_axis': [
            for (final e in sample.expected)
              {'start_ms': e.$1, 'end_ms': e.$2, 'text': e.$3},
          ],
          'result': result,
          'course': course,
          'ffi_original_job': job,
          'ffi_errors': {
            'changed_source': conflict,
            'invalid_format_content': malformed,
          },
          'same_db_rpc': replay,
          'independent_rpc': independentResponses,
          'ffi_oracle': ffiOracle,
          'rpc_oracle': rpcOracle,
        });
      },
      skip: skip,
      timeout: const Timeout(Duration(minutes: 1)),
    );
  }
}
