import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const _id = '019a0000-0000-7000-8000-000000009101';
const _credential = 'LINEWISE_DISPLAY_ENTRY_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _now = 1700000000000;
const _source = '1\n00:00:00,000 --> 00:00:01,000\nHello display contract.\n';
const _auditSqlite = r'''
import hashlib,json,pathlib,sqlite3,sys
p=pathlib.Path(sys.argv[1]).resolve()
c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True)
raw=[{'task_id':t,'hash':h,'actual_hash':hashlib.sha256(b).hexdigest(),'bytes':len(b)} for t,h,b in c.execute('SELECT task_id,hash,bytes FROM raw_responses ORDER BY task_id')]
assert all(r['hash']==r['actual_hash'] for r in raw)
tables=('raw_responses','materials','sentences','tasks','task_dispatch','dispatch_attempt_audit','processing_commands')
result={'raw':raw,'counts':{t:c.execute('SELECT COUNT(*) FROM '+t).fetchone()[0] for t in tables},'materials':[json.loads(r[0]) for r in c.execute('SELECT json FROM materials ORDER BY material_id')]}
c.close()
print(json.dumps(result))
''';

Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);

class _Rpc {
  _Rpc(this.process) {
    process.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen(
          (line) {
            final response = _map(jsonDecode(line));
            final receiver = _pending.remove(response['id']);
            if (receiver == null) throw StateError('Unexpected RPC response');
            receiver.complete(response);
          },
          onDone: () {
            for (final receiver in _pending.values) {
              receiver.completeError(
                StateError('RPC exited before its response'),
              );
            }
            _pending.clear();
          },
        );
    process.stderr.transform(utf8.decoder).listen(errors.write);
  }
  final Process process;
  final errors = StringBuffer();
  final _pending = <int, Completer<Map<String, dynamic>>>{};
  int _serial = 0;

  Future<dynamic> query(Map<String, dynamic> command) async {
    final id = ++_serial;
    final receiver = Completer<Map<String, dynamic>>();
    _pending[id] = receiver;
    process.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': 'workspace_command',
        'params': command,
      }),
    );
    await process.stdin.flush();
    final response = await receiver.future.timeout(const Duration(seconds: 15));
    expect(response['error'], isNull, reason: jsonEncode(response));
    return response['result'];
  }

  Future<void> close() async {
    await process.stdin.close();
    expect(
      await process.exitCode.timeout(const Duration(seconds: 15)),
      0,
      reason: errors.toString(),
    );
    expect(_pending, isEmpty);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final skip = [dll, headless, python].any((value) => value == null)
      ? 'Set fixed DLL/headless and development-only SQLite auditor Python'
      : false;

  test(
    'NativeWorkspaceApi/RPC display rename hide and cold replay agree',
    () async {
      final parent = await Directory(
        'build/native-queue-display-entry-contract',
      ).absolute.create(recursive: true);
      final root = await parent.createTemp('actual-');
      final source = await File('${root.path}/input.srt')
          .writeAsString(_source);
      final originalSource = await source.readAsBytes();
      final calls = <Map<String, dynamic>>[];
      final handlerErrors = <String>[];
      String phase = '';
      final peer = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
      peer.listen((request) async {
        try {
          final wire = _map(
            jsonDecode(await utf8.decoder.bind(request).join()),
          );
          final input = _map(
            jsonDecode(wire['messages'][1]['content'] as String),
          );
          expect(request.uri.path, '/chat/completions');
          expect(input['operation'], 'group_fragments');
          calls.add({'phase': phase, 'input': input});
          request.response.headers.contentType = ContentType.json;
          request.response.write(
            jsonEncode({
              'choices': [
                {
                  'finish_reason': 'stop',
                  'message': {
                    'content': jsonEncode({
                      'groups': [
                        [0],
                      ],
                    }),
                  },
                },
              ],
            }),
          );
          await request.response.close();
        } catch (error, stack) {
          handlerErrors.add('$error\n$stack');
          request.response.statusCode = 500;
          await request.response.close();
        }
      });
      final config = {
        'profiles': [
          {
            'id': 'display-entry-fixture',
            'endpoint': 'http://127.0.0.1:${peer.port}/chat/completions',
            'model': 'declared-display-fixture',
            'credential_ref': _credential,
            'timeout_ms': 10000,
          },
        ],
        'routes': {'group_fragments': 'display-entry-fixture'},
      };
      final configFile = await File('${root.path}/services.json')
          .writeAsString(jsonEncode(config));
      final pending = PendingWrite(
        _id,
        'queue_import',
        {'source_path': source.path, 'format': 'srt', 'language': 'en'},
        _now,
        receiptKind: WriteReceiptKind.queueAdmission,
        displayName: '原始素材.srt',
      );
      final rpcSubmission = {
        'queue_submit': {
          'command': {
            'subtitle': {
              'request': {
                'idempotency_key': _id,
                'source': originalSource,
                'format': 'srt',
                'language': 'en',
                'media_duration_ms': null,
              },
            },
          },
          'now_ms': _now,
          'display_name': '原始素材.srt',
        },
      };
      final outcomes = <String, dynamic>{};

      Future<dynamic> audit(String db) async {
        final result = await Process.run(python!, ['-c', _auditSqlite, db]);
        expect(result.exitCode, 0, reason: '${result.stderr}');
        return jsonDecode(result.stdout as String);
      }

      await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
      try {
        for (final entry in ['ffi', 'rpc']) {
          phase = entry;
          final db = '${root.path}/$entry.sqlite';
          NativeWorkspaceApi? api;
          _Rpc? rpc;
          Future<void> open() async {
            if (entry == 'ffi') {
              api = NativeWorkspaceApi(platformIsAndroid: false);
              await api!.open(db);
              await api!.configure(config, {_credential: _secret});
            } else {
              rpc = _Rpc(
                await Process.start(
                  headless!,
                  ['--db', db, '--config', configFile.path],
                  environment: {_credential: _secret},
                ),
              );
            }
          }

          Future<dynamic> query(Map<String, dynamic> command) =>
              api != null ? api!.query(command) : rpc!.query(command);
          Future<void> close() async {
            if (api != null) {
              await api!.closeSession();
              api = null;
            } else {
              await rpc!.close();
              rpc = null;
            }
          }

          await open();
          try {
            final acknowledgement = api != null
                ? await api!.write(pending)
                : await rpc!.query(rpcSubmission);
            expect(acknowledgement['request_id'], _id);
            final watch = Stopwatch()..start();
            late Map<String, dynamic> completed;
            while (true) {
              completed = _map(
                await query({
                  'queue_get': {'request_id': _id},
                }),
              );
              if (completed['state'] == 'completed') break;
              expect(watch.elapsed, lessThan(const Duration(seconds: 15)));
              expect(completed['state'], isIn(['queued', 'active']));
              await Future<void>.delayed(const Duration(milliseconds: 20));
            }
            final material = completed['result']['material_id'] as String;
            final beforeCourse = await query({
              'course': {'material_id': material},
            });
            final beforeExport = await query({
              'export': {'material_id': material},
            });
            expect(beforeExport, beforeCourse);
            final beforeAudit = await audit(db);
            final renamedJob = await query({
              'queue_rename': {
                'request_id': _id,
                'display_name': '  已完成·课程 α  ',
              },
            });
            expect(renamedJob['display_name'], '已完成·课程 α');
            final renamedCourse = await query({
              'rename_course': {
                'material_id': material,
                'display_name': '  学习课程·中文 α  ',
              },
            });
            final current = await query({
              'queue_get': {'request_id': _id},
            });
            expect(current['display_name'], '学习课程·中文 α');
            final hidden = await query({
              'queue_delete': {
                'request_id': _id,
                'expected_revision': current['revision'],
              },
            });
            expect(hidden, {'request_id': _id, 'hidden': true});
            final after = await query({
              'queue_get': {'request_id': _id},
            });
            expect(after['hidden'], true);
            expect(after['result'], completed['result']);
            final snapshot = await query({'queue_snapshot': {}});
            expect(snapshot['jobs'], isEmpty);
            final course = _map(
              await query({
                'course': {'material_id': material},
              }),
            );
            expect(course['display_name'], '学习课程·中文 α');
            final originalCourse = _map(beforeCourse)..remove('display_name');
            expect({...course}..remove('display_name'), originalCourse);
            expect(
              await query({
                'export': {'material_id': material},
              }),
              course,
            );
            final postAudit = await audit(db);
            expect(
              postAudit,
              beforeAudit,
              reason: 'Display metadata must preserve raw, material and dispatch evidence',
            );
            await close();
            await open();
            final reopenedJob = await query({
              'queue_get': {'request_id': _id},
            });
            final replay = api != null
                ? await api!.write(pending)
                : await rpc!.query(rpcSubmission);
            expect(replay, reopenedJob);
            expect(reopenedJob, after);
            expect(await query({'queue_snapshot': {}}), snapshot);
            expect(
              await query({
                'course': {'material_id': material},
              }),
              course,
            );
            expect(
              await query({
                'export': {'material_id': material},
              }),
              course,
            );
            expect(await audit(db), beforeAudit);
            outcomes[entry] = {
              'completed': completed,
              'renamed_job': renamedJob,
              'renamed_course': renamedCourse,
              'hidden': hidden,
              'job_after_hidden_and_reopen': reopenedJob,
              'snapshot': snapshot,
              'course': course,
              'export': course,
              'audit': postAudit,
            };
            await File('${root.path}/$entry-outcome.json').writeAsString(
              const JsonEncoder.withIndent('  ').convert(outcomes[entry]),
            );
          } finally {
            await close();
          }
          expect(calls.where((call) => call['phase'] == entry), hasLength(1));
        }
        expect(handlerErrors, isEmpty);
        expect(calls.first['input'], calls.last['input']);
        expect(outcomes['ffi'], outcomes['rpc']);
        expect(await source.readAsBytes(), originalSource);
        await File('${root.path}/evidence.json').writeAsString(
          const JsonEncoder.withIndent('  ').convert({
            'status': 'passed',
            'dll': dll,
            'headless': headless,
            'outcomes': outcomes,
            'http': calls,
            'scope': 'NativeWorkspaceApi queued subtitle, queue/course rename, hide, cold replay; independent RPC SQLite, no installed GUI/cloud/model/hearing',
          }),
        );
        // ignore: avoid_print
        print('QUEUE_DISPLAY_ENTRY_PROOF|${root.path}');
      } finally {
        RustLib.dispose();
        await peer.close(force: true);
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(minutes: 2)),
  );
}
