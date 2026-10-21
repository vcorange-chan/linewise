import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/frb_generated.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';

const _reference = 'LINEWISE_QUEUE_WIDGET_SYNTHETIC';
const _credential = 'synthetic-loopback-only';
Map<String, dynamic> _map(dynamic value) =>
    Map<String, dynamic>.from(value as Map);
Future<dynamic> _query(Map<String, dynamic> command) async =>
    jsonDecode(await native.workspaceCommand(commandJson: jsonEncode(command)));

/// A real local HTTP peer with controlled reply/connection loss. No model or
/// external API; business decisions, cancellation and FIFO all execute in Rust.
class _Peer {
  _Peer(this.server, {required this.dropAfterBody, required this.holdFirst}) {
    _subscription = server.listen((request) {
      _handlers.add(_handle(request));
    });
  }
  final HttpServer server;
  final bool dropAfterBody;
  final bool holdFirst;
  late final StreamSubscription<HttpRequest> _subscription;
  final _handlers = <Future<void>>[];
  final calls = <Map<String, dynamic>>[];
  final errors = <String>[];
  final wireClosures = <String>[];
  final firstEntered = Completer<void>();
  final releaseFirst = Completer<void>();
  Future<dynamic> Function()? onSecondArrival;
  dynamic firstStateWhenSecondArrived;

  Map<String, dynamic> get config => {
    'profiles': [
      for (final id in ['primary', 'independent'])
        {
          'id': id,
          'endpoint': 'http://127.0.0.1:${server.port}/$id/chat/completions',
          'model': 'explicit-$id-loopback-fixture',
          'credential_ref': _reference,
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

  Future<void> _handle(HttpRequest request) async {
    var ordinal = 0;
    try {
      final wire = _map(jsonDecode(await utf8.decoder.bind(request).join()));
      final input = _map(jsonDecode(wire['messages'][1]['content'] as String));
      ordinal = calls.length + 1;
      calls.add({
        'ordinal': ordinal,
        'received_utc': DateTime.now().toUtc().toIso8601String(),
        'path': request.uri.path,
        'operation': input['operation'],
        'input': input,
      });
      if (ordinal == 1 && !firstEntered.isCompleted) firstEntered.complete();
      if (dropAfterBody) {
        // Receipt of the complete body is the fixture's independent send proof.
        final socket = await request.response.detachSocket(writeHeaders: false);
        socket.destroy();
        wireClosures.add('request-$ordinal:closed-after-complete-request-body');
        return;
      }
      if (ordinal == 1 && holdFirst) await releaseFirst.future;
      if (ordinal == 2 && onSecondArrival != null) {
        firstStateWhenSecondArrived = await onSecondArrival!();
      }
      if (input['operation'] != 'group_fragments') {
        throw StateError('Unexpected fixture operation ${input['operation']}');
      }
      final response = input['mode'] == 'grouping_seam'
          ? {'decision': 'keep'}
          : {
              'groups': [
                for (var i = 0; i < (input['cues'] as List).length; i++) [i],
              ],
            };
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
      if (holdFirst &&
          ordinal == 1 &&
          (error is HttpException || error is SocketException)) {
        wireClosures.add('cancelled-first-request:${error.runtimeType}');
      } else {
        errors.add('$error\n$stack');
      }
    }
  }

  Future<void> close() async {
    if (!releaseFirst.isCompleted) releaseFirst.complete();
    await server.close(force: true);
    await _subscription.cancel();
    await Future.wait(_handlers).timeout(const Duration(seconds: 5));
  }
}

void main() {
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final python = Platform.environment['LINEWISE_CONTRACT_PYTHON'];
  final proofRoot = Platform.environment['LINEWISE_QUEUE_WIDGET_PROOF_DIR'];
  final enabled = Platform.environment['LINEWISE_QUEUE_WIDGET_CONTRACT'] == '1';
  final skip = !enabled || dll == null || python == null || proofRoot == null
      ? 'Requires explicit fixed DLL, private proof directory and loopback-only execution window'
      : false;
  var serial = 0;
  final observations = <Map<String, dynamic>>[];
  late Directory suite;
  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory(proofRoot!).create(recursive: true);
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await File('${suite.path}/summary.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({
        'scope': 'Widgets/controller plus actual fixed Rust FFI and real SQLite; local HTTP fixtures only',
        'dll': dll,
        'cases': observations,
        'limits': [
          'Not installed GUI, Android, audio, real service or model quality evidence.',
          'Close/reopen creates a new actual Rust session/worker, not a killed OS GUI process.',
          'No synthetic Interrupted database mutation or inferred native-stage exit proof.',
        ],
      }),
    );
    // ignore: avoid_print
    print('QUEUE_WIDGET_FFI_PROOF|${suite.path}');
  });

  Future<WorkspaceController> open(Directory root, _Peer peer) async {
    await File('${root.path}/settings.json').writeAsString(
      jsonEncode({'services': peer.config, 'preferences': <String, dynamic>{}}),
    );
    final controller = WorkspaceController(
      api: NativeWorkspaceApi(platformIsAndroid: false),
      root: root,
      queueProcessing: true,
      loadSecrets: () async => {_reference: _credential},
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () =>
            '019a0000-0000-7000-8000-${(++serial).toString().padLeft(12, '0')}',
      ),
    );
    await controller.start().timeout(const Duration(seconds: 20));
    expect(controller.ready, isTrue);
    expect(controller.serviceSettingsLoaded, isTrue);
    expect(controller.serviceSettingsReadError, isNull);
    expect(controller.notice, isNot(contains('设置暂时无法加载')));
    return controller;
  }

  Future<Map<String, dynamic>> job(String id) async => _map(
    await _query({
      'queue_get': {'request_id': id},
    }),
  );

  Future<Map<String, dynamic>> waitJob(
    String id,
    bool Function(Map<String, dynamic>) predicate,
  ) async {
    final deadline = DateTime.now().add(const Duration(seconds: 25));
    Map<String, dynamic>? last;
    while (DateTime.now().isBefore(deadline)) {
      last = await job(id);
      if (predicate(last)) return last;
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    throw StateError('Bounded actual queue wait expired: $last');
  }

  Future<Map<String, dynamic>> stored(Directory root) async {
    final result = await Process.run(python!, [
      '-I',
      '-c',
      r'''
import json,pathlib,sqlite3,sys
p=pathlib.Path(sys.argv[1]).resolve(); c=sqlite3.connect(p.as_uri()+'?mode=ro',uri=True)
def rows(sql): return [dict(r) for r in c.execute(sql)]
c.row_factory=sqlite3.Row
out={'jobs':rows('SELECT request_id,enqueue_seq,state,stage,revision,generation,owner_id,owner_term,cancel_requested FROM processing_jobs ORDER BY enqueue_seq'),
'worker':rows('SELECT * FROM processing_worker'),
'counts':{t:c.execute('SELECT count(*) FROM '+t).fetchone()[0] for t in ('processing_jobs','tasks','task_dispatch','dispatch_attempt_audit','checkpoints','raw_responses','materials')},
'raw':rows('SELECT task_id,hash,length(bytes) AS byte_length FROM raw_responses ORDER BY task_id'),
'audit':rows('SELECT task_id,ordinal,attempt,request_hash,json FROM dispatch_attempt_audit ORDER BY task_id,ordinal'),
'checkpoints':rows('SELECT task_id,ordinal,json FROM checkpoints ORDER BY task_id,ordinal')}
c.close(); print(json.dumps(out))
''',
      '${root.path}/linewise.sqlite',
    ]).timeout(const Duration(seconds: 10));
    expect(result.exitCode, 0, reason: '${result.stderr}');
    return _map(jsonDecode(result.stdout as String));
  }

  Future<String> submit(
    WorkspaceController controller,
    Directory root,
    String label,
  ) async {
    final source = await File('${root.path}/$label.srt').writeAsString(
      '1\n00:00:00,000 --> 00:00:02,000\n$label lesson has enough ordinary words for the real shared grouping operation today.\n',
    );
    await controller.importSubtitle(
      source.path,
      'en',
      displayName: '$label loopback fixture',
    );
    expect(controller.lastSubmittedJobId, isNotNull, reason: controller.notice);
    return controller.lastSubmittedJobId!;
  }

  Widget panel(WorkspaceController controller) => MaterialApp(
    home: Scaffold(
      body: SingleChildScrollView(
        child: ListenableBuilder(
          listenable: controller,
          builder: (context, child) =>
              ProcessingJobsPanel(workspace: controller),
        ),
      ),
    ),
  );

  testWidgets(
    'actual cancel button releases FIFO and retained cancellation survives session reopen',
    (tester) async {
      final root = (await tester.runAsync(
        () => Directory('${suite.path}/cancel-reopen').create(),
      ))!;
      late _Peer peer;
      var peerCreated = false;
      WorkspaceController? controller;
      final trace = <String, dynamic>{'case': 'cancel-ui-fifo-session-reopen'};
      observations.add(trace);
      try {
        await tester.runAsync(() async {
          peer = _Peer(
            await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
            dropAfterBody: false,
            holdFirst: true,
          );
          peerCreated = true;
          controller = await open(root, peer);
          trace['first_id'] = await submit(controller!, root, 'First');
          await peer.firstEntered.future.timeout(const Duration(seconds: 15));
          trace['second_id'] = await submit(controller!, root, 'Second');
          trace['before_cancel'] = await job(trace['first_id'] as String);
          expect(trace['before_cancel']['state'], 'active');
          expect((await job(trace['second_id'] as String))['state'], 'queued');
          peer.onSecondArrival = () => job(trace['first_id'] as String);
          await controller!.refreshProcessing();
        });
        await tester.pumpWidget(panel(controller!));
        final stop = find.byKey(ValueKey('cancel-job-${trace['first_id']}'));
        expect(stop, findsOneWidget);
        await tester.runAsync(() async {
          await tester.tap(stop);
          trace['cancelled'] = await waitJob(
            trace['first_id'] as String,
            (value) => value['state'] == 'cancelled',
          );
          trace['second_completed'] = await waitJob(
            trace['second_id'] as String,
            (value) => value['state'] == 'completed',
          );
          trace['first_at_second_dispatch'] = peer.firstStateWhenSecondArrived;
          expect(trace['first_at_second_dispatch']['state'], 'cancelled');
          expect(trace['first_at_second_dispatch']['cancel_requested'], isTrue);
          if (!peer.releaseFirst.isCompleted) peer.releaseFirst.complete();
          await controller!.refreshProcessing();
          trace['before_reopen_db'] = await stored(root);
        });
        await tester.pump();
        expect(find.text('已停止'), findsOneWidget);
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.runAsync(() async {
          await controller!.close().timeout(const Duration(seconds: 20));
          controller!.dispose();
          controller = null;
          controller = await open(root, peer);
          expect(
            (await job(trace['first_id'] as String))['state'],
            'cancelled',
          );
          trace['third_id'] = await submit(controller!, root, 'Third');
          trace['third_completed'] = await waitJob(
            trace['third_id'] as String,
            (value) => value['state'] == 'completed',
          );
          trace['after_reopen_db'] = await stored(root);
          expect(peer.calls.length, 3);
          expect(peer.errors, isEmpty);
          trace['http_receipts'] = peer.calls;
          trace['wire_closures'] = peer.wireClosures;
        });
        trace['passed'] = true;
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.runAsync(() async {
          if (peerCreated && !peer.releaseFirst.isCompleted) {
            peer.releaseFirst.complete();
          }
          await controller?.close().timeout(const Duration(seconds: 20));
          controller?.dispose();
          if (peerCreated) await peer.close();
          await File('${root.path}/case.json')
              .writeAsString(const JsonEncoder.withIndent('  ').convert(trace));
        });
      }
    },
    skip: skip != false,
  );

  testWidgets(
    'actual unknown-result resume button never dispatches the request again',
    (tester) async {
      final root = (await tester.runAsync(
        () => Directory('${suite.path}/unknown-retry').create(),
      ))!;
      late _Peer peer;
      var peerCreated = false;
      WorkspaceController? controller;
      final trace = <String, dynamic>{
        'case': 'unknown-ui-resume-does-not-resend',
      };
      observations.add(trace);
      try {
        await tester.runAsync(() async {
          peer = _Peer(
            await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
            dropAfterBody: true,
            holdFirst: false,
          );
          peerCreated = true;
          controller = await open(root, peer);
          trace['request_id'] = await submit(controller!, root, 'Unknown');
          await peer.firstEntered.future.timeout(const Duration(seconds: 15));
          trace['before_retry'] = await waitJob(
            trace['request_id'] as String,
            (value) => ![
              'queued',
              'active',
              'restoring',
              'cancelling',
            ].contains(value['state']),
          );
          expect(trace['before_retry']['failure']['kind'], 'ambiguous');
          expect(trace['before_retry']['allowed_actions'], contains('resume'));
          trace['before_db'] = await stored(root);
          await controller!.refreshProcessing();
        });
        await tester.pumpWidget(panel(controller!));
        final resume = find.byKey(
          ValueKey('resume-job-${trace['request_id']}'),
        );
        expect(resume, findsOneWidget);
        expect(find.textContaining('结果未知，需核对原任务'), findsOneWidget);
        await tester.runAsync(() async {
          await tester.tap(resume);
          // Await the real UI action's accepted projection, then native settlement.
          final actionDeadline = DateTime.now().add(
            const Duration(seconds: 20),
          );
          while (controller!.queueActionsInFlight.contains(
            trace['request_id'],
          )) {
            if (DateTime.now().isAfter(actionDeadline)) {
              throw StateError('Actual resume UI action did not complete');
            }
            await Future<void>.delayed(const Duration(milliseconds: 20));
          }
          trace['after_retry'] = await waitJob(
            trace['request_id'] as String,
            (value) =>
                (value['revision'] as num) >
                    (trace['before_retry']['revision'] as num) &&
                ![
                  'queued',
                  'active',
                  'restoring',
                  'cancelling',
                ].contains(value['state']),
          );
          trace['after_db'] = await stored(root);
          expect(peer.calls.length, 1);
          expect(trace['after_retry']['failure']['kind'], 'ambiguous');
          expect(trace['after_db']['audit'], trace['before_db']['audit']);
          expect(trace['after_db']['raw'], trace['before_db']['raw']);
          expect(
            trace['after_db']['counts']['task_dispatch'],
            trace['before_db']['counts']['task_dispatch'],
          );
          trace['http_receipts'] = peer.calls;
          trace['wire_closures'] = peer.wireClosures;
          expect(peer.errors, isEmpty);
        });
        trace['passed'] = true;
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.runAsync(() async {
          await controller?.close().timeout(const Duration(seconds: 20));
          controller?.dispose();
          if (peerCreated) await peer.close();
          await File('${root.path}/case.json')
              .writeAsString(const JsonEncoder.withIndent('  ').convert(trace));
        });
      }
    },
    skip: skip != false,
  );

  testWidgets(
    'actual DLL runtime failure crosses queue snapshot and survives failed close',
    (tester) async {
      final root = (await tester.runAsync(
        () => suite.createTemp('runtime-failure-'),
      ))!;
      late _Peer peer;
      var peerCreated = false;
      WorkspaceController? controller;
      const code = 'processing.queue_settlement_failed';
      const message = '无法保存任务结算状态，原任务与已保存结果保留。';
      final trace = <String, dynamic>{
        'case': 'runtime-failure-dll-controller-close',
      };
      observations.add(trace);
      try {
        await tester.runAsync(() async {
          peer = _Peer(
            await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
            dropAfterBody: false,
            holdFirst: false,
          );
          peerCreated = true;
          controller = await open(root, peer);
          final injected = await Process.run(python!, [
            '-I',
            '-c',
            r'''
import pathlib,sqlite3,sys
root=pathlib.Path(sys.argv[1]).resolve(); proof=pathlib.Path(sys.argv[2]).resolve()
assert root!=proof and root.is_relative_to(proof)
p=(root/'linewise.sqlite').resolve()
assert p.parent==root and p.is_file()
c=sqlite3.connect(p)
c.execute("CREATE TRIGGER fail_queue_ack BEFORE UPDATE OF result ON processing_jobs WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'synthetic-sql-no-leak'); END;")
c.commit(); c.close()
print('private_completion_ack_trigger_installed')
''',
            root.path,
            suite.path,
          ]).timeout(const Duration(seconds: 10));
          trace['trigger_actual_exit'] = injected.exitCode;
          expect(injected.exitCode, 0, reason: '${injected.stderr}');
          trace['request_id'] = await submit(
            controller!,
            root,
            'RuntimeFailure',
          );
          await peer.firstEntered.future.timeout(const Duration(seconds: 15));
          final deadline = DateTime.now().add(const Duration(seconds: 25));
          Map<String, dynamic> snapshot;
          while (true) {
            snapshot = _map(await _query({'queue_snapshot': {}}));
            if (snapshot['runtime_failure'] != null) break;
            if (DateTime.now().isAfter(deadline)) {
              throw StateError('Public runtime failure was not observed');
            }
            await Future<void>.delayed(const Duration(milliseconds: 20));
          }
          trace['runtime_failure'] = snapshot['runtime_failure'];
          expect(snapshot['runtime_failure'], {
            'code': code,
            'message': message,
          });
          expect(snapshot['runtime_notice'], isNotNull);
          expect(
            jsonEncode(snapshot),
            isNot(contains('synthetic-sql-no-leak')),
          );
          expect(jsonEncode(snapshot), isNot(contains(root.path)));
          expect((snapshot['jobs'] as List).single['allowed_actions'], isEmpty);
          await controller!.refreshProcessing();
          trace['queue_notice'] = controller!.queueNotice;
          expect(controller!.runtimeFailureNotice, '$message\n诊断码：$code');
          expect(controller!.queueNotice, contains(snapshot['runtime_notice']));
          expect(controller!.queueNotice, contains('$message\n诊断码：$code'));
          expect(
            controller!.queueNotice,
            isNot(contains('synthetic-sql-no-leak')),
          );
          expect(controller!.queueNotice, isNot(contains(root.path)));
          expect(peer.calls, hasLength(1));
        });
        await tester.pumpWidget(panel(controller!));
        expect(find.textContaining('诊断码：$code'), findsOneWidget);
        await tester.runAsync(() async {
          await expectLater(
            controller!.close().timeout(const Duration(seconds: 20)),
            throwsA(isA<AnyhowException>()),
          );
          trace['first_close_failed'] = true;
          trace['close_failure_notice'] = controller!.notice;
          expect(controller!.closing, isTrue);
          expect(controller!.notice, contains('关闭尚未完成'));
          expect(controller!.notice, contains('$message\n诊断码：$code'));
          expect(controller!.notice, isNot(contains('synthetic-sql-no-leak')));
          expect(controller!.notice, isNot(contains(root.path)));
          expect(peer.calls, hasLength(1));
          await controller!.close().timeout(const Duration(seconds: 20));
          trace['second_close_succeeded'] = true;
          trace['closed_db'] = await stored(root);
          expect(trace['closed_db']['counts']['materials'], 1);
          expect(trace['closed_db']['counts']['raw_responses'], 1);
          expect(peer.calls, hasLength(1));
          expect(peer.errors, isEmpty);
          trace['http_receipts'] = peer.calls;
          trace['passed'] = true;
        });
      } finally {
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.runAsync(() async {
          try {
            await controller?.close().timeout(const Duration(seconds: 20));
          } finally {
            controller?.dispose();
            if (peerCreated) await peer.close();
            await File(
              '${root.path}/case.json',
            ).writeAsString(const JsonEncoder.withIndent('  ').convert(trace));
          }
        });
      }
    },
    skip: skip != false,
  );
}
