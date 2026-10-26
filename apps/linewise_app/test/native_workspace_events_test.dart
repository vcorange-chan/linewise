import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:linewise_app/src/rust/api/session.dart' as native;
import 'package:linewise_app/src/rust/api/workspace_events.dart' as typed;
import 'package:linewise_app/src/rust/frb_generated.dart';

const _credential = 'LINEWISE_TYPED_EVENT_FIXTURE';
const _secret = 'synthetic-loopback-only';
const _now = 1700000000000;
String _id(int n) => '019a0000-0000-7000-8000-${n.toString().padLeft(12, '0')}';
String _source(String text) => '1\n00:00:00,000 --> 00:00:01,000\n$text\n';

// Transport conversion only. Sequence is the original AppEvent sequence;
// an empty typed batch never synthesizes a business event or a completion.
Map<String, dynamic> _canonical(typed.WorkspaceEvent value) => {
  'seq': value.seq.toInt(),
  'event': switch (value.event) {
    typed.WorkspaceEventKind_ImportStarted() => {'kind': 'import_started'},
    typed.WorkspaceEventKind_TaskStageChanged(:final stage, :final percent) => {
      'kind': 'task_stage_changed',
      'stage': switch (stage) {
        typed.ProcessingStage.asr => 'asr',
        typed.ProcessingStage.segment => 'segment',
        typed.ProcessingStage.refill => 'refill',
        typed.ProcessingStage.resegment => 'resegment',
        typed.ProcessingStage.rewrite => 'rewrite',
        typed.ProcessingStage.mute => 'mute',
        typed.ProcessingStage.translate => 'translate',
        typed.ProcessingStage.export_ => 'export',
      },
      'percent': percent,
    },
    typed.WorkspaceEventKind_MaterialReady(:final materialId) => {
      'kind': 'material_ready',
      'material_id': materialId,
    },
    typed.WorkspaceEventKind_TextTailDeferred(
      :final requestFingerprint,
      :final coverage,
    ) =>
      {
        'kind': 'text_tail_deferred',
        'request_fingerprint': requestFingerprint,
        'coverage': {
          'source_binding': coverage.sourceBinding,
          'verified_units': coverage.verifiedUnits.toInt(),
          'total_units': coverage.totalUnits.toInt(),
          'model_pending_tail': switch (coverage.modelPendingTail) {
            final tail? => {
              'start': tail.start.toInt(),
              'end': tail.end.toInt(),
            },
            null => null,
          },
          'source_complete': coverage.sourceComplete,
          'reason': switch (coverage.reason) {
            typed.TailRecoveryReason.missingTail => 'missing_tail',
            typed.TailRecoveryReason.shortDeclaredTail => 'short_declared_tail',
            typed.TailRecoveryReason.unfinishedEofSuffix =>
              'unfinished_eof_suffix',
          },
        },
      },
  },
};

Future<List<dynamic>> _poll(int after) async => jsonDecode(
  await native.workspaceCommand(
    commandJson: jsonEncode({
      'events_since': {'seq': after},
    }),
  ),
) as List<dynamic>;

class _Observer {
  _Observer(int after) {
    subscription = typed
        .subscribeWorkspaceEvents(afterSeq: BigInt.from(after))
        .listen(
          (batch) {
            batches.add(batch.map(_canonical).toList());
            _signal();
          },
          onError: (Object error, StackTrace stack) {
            errors.add('$error\n$stack');
            _signal();
          },
          onDone: () {
            done.complete();
            _signal();
          },
        );
  }
  late final StreamSubscription<List<typed.WorkspaceEvent>> subscription;
  final batches = <List<Map<String, dynamic>>>[];
  final errors = <String>[];
  final done = Completer<void>();
  var _changed = Completer<void>();
  List<Map<String, dynamic>> get events => batches.expand((v) => v).toList();
  int get emptyBatches => batches.where((v) => v.isEmpty).length;
  void _signal() {
    final prior = _changed;
    _changed = Completer<void>();
    prior.complete();
  }

  Future<void> until(bool Function() predicate) async {
    final limit = DateTime.now().add(const Duration(seconds: 10));
    while (!predicate()) {
      if (errors.isNotEmpty) throw StateError(errors.join('\n'));
      if (done.isCompleted) throw StateError('Stream closed before predicate');
      final remaining = limit.difference(DateTime.now());
      if (remaining.isNegative) throw TimeoutException('Typed event predicate');
      await _changed.future.timeout(remaining);
    }
    expect(errors, isEmpty);
  }

  Future<void> ready(String id) =>
      until(() => events.any((v) => v['event']['material_id'] == id));
  Future<void> cancel() => subscription.cancel();
  Map<String, dynamic> get proof => {
    'batches': batches,
    'empty_batches': emptyBatches,
    'canonical_events': events,
    'native_stream_done': done.isCompleted,
    'errors': errors,
  };
}

class _Fixture {
  _Fixture(this.server) {
    server.listen((request) async {
      try {
        final body = jsonDecode(await utf8.decoder.bind(request).join()) as Map;
        final input =
            jsonDecode(body['messages'][1]['content'] as String) as Map;
        expect(input['operation'], 'group_fragments');
        expect((input['cues'] as List), hasLength(1));
        inputs.add(input);
        if (blockNext) {
          blockNext = false;
          entered.complete();
          await release.future;
        }
        request.response.headers.contentType = ContentType.json;
        request.response.write(
          jsonEncode({
            'choices': [
              {
                'finish_reason': 'stop',
                'message': {'content': '{"groups":[[0]]}'},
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
  final inputs = <Map>[], errors = <String>[];
  final entered = Completer<void>(), release = Completer<void>();
  bool blockNext = false;
  Map<String, dynamic> get config => {
    'profiles': [
      {
        'id': 'typed-event-fixture',
        'endpoint': 'http://127.0.0.1:${server.port}/chat/completions',
        'model': 'explicit-grouping-fixture',
        'credential_ref': _credential,
        'timeout_ms': 10000,
      },
    ],
    'routes': {'group_fragments': 'typed-event-fixture'},
  };
  Future<void> close() async {
    if (!release.isCompleted) release.complete();
    await server.close(force: true);
  }
}

class _Rpc {
  _Rpc(this.child) {
    child.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(
      (line) {
        final response = jsonDecode(line) as Map<String, dynamic>;
        pending.remove(response['id'])!.complete(response);
      },
    );
    child.stderr.transform(utf8.decoder).listen(errors.write);
  }
  final Process child;
  final pending = <int, Completer<Map<String, dynamic>>>{};
  final errors = StringBuffer();
  int serial = 0;
  Future<dynamic> call(String method, dynamic params) async {
    final id = ++serial;
    final done = Completer<Map<String, dynamic>>();
    pending[id] = done;
    child.stdin.writeln(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': id,
        'method': method,
        'params': params,
      }),
    );
    await child.stdin.flush();
    final response = await done.future.timeout(const Duration(seconds: 15));
    expect(response['error'], isNull, reason: jsonEncode(response));
    return response['result'];
  }

  Future<void> close() async {
    await child.stdin.close();
    expect(
      await child.exitCode.timeout(const Duration(seconds: 15)),
      0,
      reason: errors.toString(),
    );
    expect(pending, isEmpty);
  }
}

Future<void> _open(String db, _Fixture fixture) async {
  await native.openSession(dbPath: db);
  await native.configureServices(
    configJson: jsonEncode(fixture.config),
    secretsJson: jsonEncode({_credential: _secret}),
  );
}

Future<native.CommandResult> _import(int id, String text) =>
    native.processSubtitle(
      request: native.ProcessSubtitleRequest(
        idempotencyKey: _id(id),
        source: Uint8List.fromList(utf8.encode(_source(text))),
        format: native.SubtitleFormat.srt,
        language: 'en',
        mediaDurationMs: BigInt.from(1000),
      ),
      nowMs: PlatformInt64Util.from(_now),
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final dll = Platform.environment['LINEWISE_FFI_LIBRARY'];
  final headless = Platform.environment['LINEWISE_HEADLESS_EXE'];
  final skip = dll == null || headless == null
      ? 'Set new same-source typed-event DLL and headless executable'
      : false;
  late Directory suite;
  final cases = <Map<String, dynamic>>[];
  setUpAll(() async {
    if (skip != false) return;
    suite = await Directory('build/native-workspace-events').absolute
        .create(recursive: true);
    suite = await suite.createTemp('actual-');
    await RustLib.init(externalLibrary: ExternalLibrary.open(dll!));
  });
  tearDownAll(() async {
    if (skip != false) return;
    await native.closeSession();
    RustLib.dispose();
    await File('${suite.path}/evidence.json').writeAsString(
      const JsonEncoder.withIndent('  ').convert({
        'dll': dll,
        'headless': headless,
        'cases': cases,
        'limits': [
          'Actual business EventLog typed stream; no Echo stream/fake events.',
          'Only synthetic one-cue subtitles and local HTTP fixture; no model/device/player/external provider.',
          'Empty typed batches are idle transport batches, never business events or task completion.',
        ],
      }),
    );
    // ignore: avoid_print
    print('WORKSPACE_EVENTS_PROOF|${suite.path}');
  });

  test(
    'typed deferred-tail diagnosis preserves canonical JSON and sequence',
    () {
      for (final (reason, wire) in [
        (typed.TailRecoveryReason.missingTail, 'missing_tail'),
        (typed.TailRecoveryReason.shortDeclaredTail, 'short_declared_tail'),
        (typed.TailRecoveryReason.unfinishedEofSuffix, 'unfinished_eof_suffix'),
      ]) {
        for (final hasTail in [false, true]) {
          final event = typed.WorkspaceEvent(
            seq: BigInt.from(7),
            event: typed.WorkspaceEventKind.textTailDeferred(
              requestFingerprint: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
              coverage: typed.TailCoverageRecovery(
                sourceBinding: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                verifiedUnits: BigInt.from(1438),
                totalUnits: BigInt.from(1466),
                modelPendingTail: hasTail
                    ? typed.SourceUnitRange(
                        start: BigInt.from(1438),
                        end: BigInt.from(1465),
                      )
                    : null,
                sourceComplete:
                    reason == typed.TailRecoveryReason.unfinishedEofSuffix,
                reason: reason,
              ),
            ),
          );
          final canonical = _canonical(event);
          expect(jsonDecode(jsonEncode(canonical)), {
            'seq': 7,
            'event': {
              'kind': 'text_tail_deferred',
              'request_fingerprint': 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
              'coverage': {
                'source_binding': 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'verified_units': 1438,
                'total_units': 1466,
                'model_pending_tail': hasTail
                    ? {'start': 1438, 'end': 1465}
                    : null,
                'source_complete':
                    reason == typed.TailRecoveryReason.unfinishedEofSuffix,
                'reason': wire,
              },
            },
          });
        }
      }
    },
  );

  test(
    'typed live/backlog events retain canonical sequence across FFI and both RPC aliases',
    () async {
      final root = await Directory('${suite.path}/canonical').create();
      final fixture = _Fixture(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      )..blockNext = true;
      final observers = <_Observer>[];
      final evidence = <String, dynamic>{
        'case': 'live-backlog-aliases',
        'status': 'started',
      };
      cases.add(evidence);
      try {
        await _open('${root.path}/ffi.sqlite', fixture);
        final live = _Observer(0);
        observers.add(live);
        await live.until(() => live.emptyBatches > 0);
        expect(live.events, isEmpty);
        expect(live.done.isCompleted, isFalse);
        expect(await _poll(0), isEmpty);
        final importing = _import(8101, 'Typed live event fixture.');
        await fixture.entered.future.timeout(const Duration(seconds: 10));
        await live.until(
          () => live.events.any(
            (e) => e['event']['kind'] == 'task_stage_changed',
          ),
        );
        final inFlight = await _poll(0);
        await live.until(() => live.events.length >= inFlight.length);
        expect(live.events, inFlight);
        expect(inFlight.first['event']['kind'], 'import_started');
        expect(
          inFlight.any((e) => e['event']['kind'] == 'material_ready'),
          isFalse,
        );
        expect(live.done.isCompleted, isFalse);
        fixture.release.complete();
        final imported = await importing;
        await live.ready(imported.materialId);
        final canonical = await _poll(0);
        expect(live.events, canonical);
        expect(canonical.last['event'], {
          'kind': 'material_ready',
          'material_id': imported.materialId,
        });
        expect(
          canonical.map((e) => e['seq']),
          List.generate(canonical.length, (i) => i + 1),
        );
        final pivot = canonical[canonical.length ~/ 2]['seq'] as int;
        final suffix = canonical.where((e) => e['seq'] > pivot).toList();
        final backlog = _Observer(pivot);
        observers.add(backlog);
        await backlog.until(() => backlog.events.length >= suffix.length);
        expect(backlog.events, suffix);
        expect(await _poll(pivot), suffix);
        expect(await _poll(canonical.last['seq'] as int), isEmpty);
        final config = await File('${root.path}/services.json')
            .writeAsString(jsonEncode(fixture.config));
        final rpc = _Rpc(
          await Process.start(
            headless!,
            ['--db', '${root.path}/rpc.sqlite', '--config', config.path],
            environment: {_credential: _secret},
          ),
        );
        try {
          final result = await rpc.call('process_subtitle', {
            'idempotency_key': _id(8101),
            'source': utf8.encode(_source('Typed live event fixture.')),
            'format': 'srt',
            'language': 'en',
            'media_duration_ms': 1000,
          });
          expect(result, {
            'material_id': imported.materialId,
            'sentence_count': imported.sentenceCount.toInt(),
          });
          final direct = await rpc.call('events_since', {'seq': 0});
          final alias = await rpc.call('workspace_command', {
            'events_since': {'seq': 0},
          });
          expect(direct, canonical);
          expect(alias, canonical);
          expect(await rpc.call('events_since', {'seq': pivot}), suffix);
          expect(
            await rpc.call('workspace_command', {
              'events_since': {'seq': pivot},
            }),
            suffix,
          );
          expect(
            await rpc.call('events_since', {'seq': canonical.last['seq']}),
            isEmpty,
          );
          evidence.addAll({
            'canonical': canonical,
            'in_flight': inFlight,
            'after_seq': pivot,
            'suffix': suffix,
            'RPC_direct': direct,
            'RPC_workspace_alias': alias,
          });
        } finally {
          await rpc.close();
        }
        expect(fixture.inputs, hasLength(2));
        expect(fixture.inputs.first, fixture.inputs.last);
        expect(fixture.errors, isEmpty);
        evidence['live'] = live.proof;
        evidence['backlog'] = backlog.proof;
        evidence['status'] = 'passed';
      } finally {
        if (!fixture.release.isCompleted) fixture.release.complete();
        for (final observer in observers) {
          await observer.cancel();
        }
        await native.closeSession();
        await fixture.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(seconds: 45)),
  );

  test(
    'cancelled receiver is isolated and real session close ends old stream before new workspace events',
    () async {
      final root = await Directory('${suite.path}/lifecycle').create();
      final fixture = _Fixture(
        await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
      );
      final observers = <_Observer>[];
      final evidence = <String, dynamic>{
        'case': 'receiver-and-session-lifetime',
        'status': 'started',
      };
      cases.add(evidence);
      try {
        await _open('${root.path}/first.sqlite', fixture);
        final cancelled = _Observer(0), survivor = _Observer(0);
        observers.addAll([cancelled, survivor]);
        await cancelled.until(() => cancelled.emptyBatches > 0);
        await survivor.until(() => survivor.emptyBatches > 0);
        await cancelled.cancel();
        final cancelledBatchCount = cancelled.batches.length;
        final resubscribed = _Observer(0);
        observers.add(resubscribed);
        await resubscribed.until(() => resubscribed.emptyBatches > 0);
        final first = await _import(8201, 'First workspace remains isolated.');
        await survivor.ready(first.materialId);
        await resubscribed.ready(first.materialId);
        final firstEvents = await _poll(0);
        expect(survivor.events, firstEvents);
        expect(resubscribed.events, firstEvents);
        expect(cancelled.events, isEmpty);
        expect(cancelled.batches, hasLength(cancelledBatchCount));
        // Native close really detaches this EventLog. Open the next DB before
        // waiting on old onDone, exercising the actual retained-log identity gate.
        await native.closeSession();
        await _open('${root.path}/second.sqlite', fixture);
        expect(await _poll(0), isEmpty);
        final fresh = _Observer(0);
        observers.add(fresh);
        final second = await _import(
          8202,
          'Second workspace has its own event log.',
        );
        await fresh.ready(second.materialId);
        await survivor.done.future.timeout(const Duration(seconds: 4));
        await resubscribed.done.future.timeout(const Duration(seconds: 4));
        final secondEvents = await _poll(0);
        expect(fresh.events, secondEvents);
        expect(secondEvents.first['seq'], 1);
        expect(first.materialId, isNot(second.materialId));
        expect(survivor.events, firstEvents);
        expect(resubscribed.events, firstEvents);
        expect(
          survivor.events.any(
            (e) => e['event']['material_id'] == second.materialId,
          ),
          isFalse,
        );
        expect(cancelled.events, isEmpty);
        expect(cancelled.batches, hasLength(cancelledBatchCount));
        expect(fresh.done.isCompleted, isFalse);
        final sequenceBeforeIdle = secondEvents.last['seq'];
        final emptiesBeforeIdle = fresh.emptyBatches;
        await fresh.until(() => fresh.emptyBatches > emptiesBeforeIdle);
        expect(fresh.events, secondEvents);
        expect((await _poll(0)).last['seq'], sequenceBeforeIdle);
        expect(
          fresh.done.isCompleted,
          isFalse,
          reason: 'Idle empty batch is not completion',
        );
        await native.closeSession();
        await fresh.done.future.timeout(const Duration(seconds: 4));
        expect(survivor.errors, isEmpty);
        expect(fresh.errors, isEmpty);
        expect(fixture.inputs, hasLength(2));
        expect(fixture.errors, isEmpty);
        evidence.addAll({
          'first_workspace': firstEvents,
          'second_workspace': secondEvents,
          'cancelled': cancelled.proof,
          'old_stream': survivor.proof,
          'subscription_after_cancellation': resubscribed.proof,
          'new_stream': fresh.proof,
          'status': 'passed',
        });
      } finally {
        for (final observer in observers) {
          await observer.cancel();
        }
        await native.closeSession();
        await fixture.close();
      }
    },
    skip: skip,
    timeout: const Timeout(Duration(seconds: 45)),
  );
}
