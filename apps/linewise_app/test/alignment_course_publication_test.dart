import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/processing_jobs.dart';

const _source = '019a0000-0000-7000-8000-000000008001';
const _accepted = '019a0000-0000-7000-8000-000000008002';
const _binding = {
  'source_request_id': _source,
  'report_sha256': 'report',
  'pcm_sha256': 'pcm',
  'sentences_sha256': 'text',
  'review_recipe': 'sentence-timing-review-v1',
};
Map<String, dynamic> _candidate(int index) => {
  'sentence_index': index,
  'text': 'Original sentence $index.',
  'start_ms': index * 1000,
  'end_ms': index * 1000 + 800,
  'low_word_indices': [1],
  'issues': <String>[],
  'eligible_for_listening_confirmation': true,
  'production_accepted': false,
  'human_listening_performed': false,
};
Map<String, dynamic> _view(String id) => {
  'material_id': id,
  'generation': 1,
  'playing': false,
  'position_ms': 0,
  'seek_ms': 0,
  'play_until_ms': 800,
  'audio_path': null,
  'progress_dirty': false,
};

class _Api implements WorkspaceApi {
  bool failCreate = false;
  Completer<dynamic>? createGate;
  final writes = <PendingWrite>[];
  final queries = <Map<String, dynamic>>[];
  final confirmations = <Map<String, dynamic>>[
    {
      'request': {
        'request_id': _accepted,
        'sentence_index': 0,
        'decision': 'accept',
      },
    },
    {
      'request': {
        'request_id': 'rejected',
        'sentence_index': 1,
        'decision': 'reject',
      },
    },
  ];
  Map<String, dynamic> receipt(PendingWrite write) => {
    'request': {...write.payload, 'request_id': write.id},
    'material_id': 'derived-course',
    'plan': {'complete_source_coverage': false},
  };
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    final route = command.keys.single;
    final value = command.values.single as Map;
    switch (route) {
      case 'queue_alignment_review':
        return {
          'request_id': _source,
          'status': 'available',
          'report_sha256': 'report',
          'pcm_sha256': 'pcm',
          'sentences_sha256': 'text',
          'confirmations': confirmations,
          'review': {
            'recipe': 'sentence-timing-review-v1',
            'word_count': 6,
            'low_word_count': 2,
            'sentences': [_candidate(0), _candidate(1)],
          },
        };
      case 'course':
        return {
          'material_id': value['material_id'],
          'reading_only': false,
          'sentences': <dynamic>[],
        };
      case 'playback':
        return _view(value['material_id'] as String);
      case 'queue_alignment_audition_open':
        return {
          'binding': _binding,
          'candidate': _candidate(0),
          'view': _view('alignment-audition:1'),
        };
      case 'queue_alignment_audition_close':
        return {'closed': true};
      case 'queue_alignment_audition_intent':
        return _view('alignment-audition:1');
    }
    throw StateError('Unexpected query $route');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (request.route == 'create_alignment_course') {
      if (failCreate) throw StateError('controlled publication failure');
      return createGate?.future ?? receipt(request);
    }
    if (request.route == 'confirm_sentence_timing') {
      final saved = {
        'request': {...request.payload, 'request_id': request.id},
        'confirmation_recipe': 'sentence-timing-confirmation-v1',
        'word_timing_verified': false,
      };
      confirmations.removeWhere(
        (value) =>
            (value['request'] as Map)['sentence_index'] ==
            request.payload['sentence_index'],
      );
      confirmations.add(saved);
      return saved;
    }
    throw StateError('Unexpected write');
  }

  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => throw StateError('No service configuration or preflight');
  @override
  Future<void> open(String path) async {}
}

class _Device implements PlaybackDevice {
  final gate = Completer<void>();
  int disposals = 0;
  @override
  Future<void> apply(Map<String, dynamic> view) async {}
  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() {
    disposals++;
    return gate.future;
  }
}

// Widget scheduling owns only in-memory journal IO. The cold-retry case below
// separately exercises the actual filesystem outside WidgetTester FakeAsync.
class _MemoryOutbox extends RequestOutbox {
  _MemoryOutbox(super.directory, {required super.newId});
  final intents = <PendingWrite>[];
  @override
  Future<PendingWrite> begin(
    String route,
    Map<String, dynamic> payload, {
    WriteReceiptKind receiptKind = WriteReceiptKind.businessResult,
    String? displayName,
    String? defaultDisplayName,
  }) async {
    for (final intent in intents) {
      if (intent.route == route &&
          jsonEncode(intent.payload) == jsonEncode(payload)) {
        return intent;
      }
    }
    final intent = PendingWrite(
      newId(),
      route,
      payload,
      123,
      receiptKind: receiptKind,
    );
    intents.add(intent);
    return intent;
  }

  @override
  Future<List<PendingWrite>> pending() async => List.of(intents);
  @override
  Future<List<CompletedWrite>> completed() async => [];
  @override
  Future<CompletedWrite?> completion(PendingWrite request) async => null;
  @override
  Future<void> finish(PendingWrite request, {dynamic result}) async =>
      intents.removeWhere((value) => value.id == request.id);
}

void main() {
  late Directory root;
  late _Api api;
  late RequestOutbox outbox;
  late WorkspaceController workspace;
  var ids = 0;
  setUp(() async {
    root = await Directory.systemTemp.createTemp('linewise-publication-ui-');
    api = _Api();
    outbox = _MemoryOutbox(
      Directory('${root.path}/outbox'),
      newId: () =>
          '019a0000-0000-7000-8000-${(8100 + ids++).toString().padLeft(12, '0')}',
    );
    workspace = WorkspaceController(api: api, root: root, outbox: outbox)
      ..ready = true
      ..course = {
        'material_id': 'original-reading',
        'reading_only': true,
        'sentences': <dynamic>[],
      };
  });
  tearDown(() async {
    await workspace.close();
    workspace.dispose();
    await root.delete(recursive: true);
  });
  Future<ShellNav> open(WidgetTester tester) async {
    final nav = ShellNav()..selectRoot(ShellPageId.progress);
    workspace.processingJobs = [
      {
        'request_id': _source,
        'operation': 'text_file',
        'requires_native_runtime': true,
        'state': 'needs_manual',
        'stage': 'refill',
        'allowed_actions': <dynamic>[],
      },
    ];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ProcessingJobsPanel(workspace: workspace, nav: nav),
        ),
      ),
    );
    await tester.tap(find.byKey(const ValueKey('alignment-review-$_source')));
    await tester.pumpAndSettle();
    return nav;
  }

  Future<void> tap(WidgetTester tester, String key) async {
    final finder = find.byKey(ValueKey(key));
    await tester.ensureVisible(finder);
    await tester.tap(finder);
    await tester.pumpAndSettle();
  }

  testWidgets('no accepted receipt offers no course completion action', (
    tester,
  ) async {
    api.confirmations.clear();
    await open(tester);
    expect(find.byKey(const ValueKey('create-alignment-course')), findsNothing);
    expect(api.writes, isEmpty);
    await tap(tester, 'close-alignment-review');
  }, skip: !Platform.isWindows);

  testWidgets(
    'explicit subset retries the same outbox request and navigates only after success',
    (tester) async {
      api.failCreate = true;
      final nav = await open(tester);
      expect(find.textContaining('将生成节选课程（1/2句）'), findsOneWidget);
      await tap(tester, 'create-alignment-course');
      final first = api.writes.single;
      expect(first.payload['confirmation_request_ids'], [_accepted]);
      expect(first.route, 'create_alignment_course');
      expect(first.payload.containsKey('start_ms'), false);
      expect(workspace.materialId, 'original-reading');
      expect(nav.current, ShellPageId.progress);
      expect(
        find.byKey(const ValueKey('alignment-review-dialog')),
        findsOneWidget,
      );
      api.failCreate = false;
      await tap(tester, 'create-alignment-course');
      expect(api.writes, hasLength(2));
      expect(api.writes.last.id, first.id);
      expect(jsonEncode(api.writes.last.payload), jsonEncode(first.payload));
      expect(workspace.materialId, 'derived-course');
      expect(nav.current, ShellPageId.review);
      expect(
        find.byKey(const ValueKey('alignment-review-dialog')),
        findsNothing,
      );
      expect(await outbox.pending(), isEmpty);
    },
    skip: !Platform.isWindows,
  );

  testWidgets(
    'new explicit save supplies its returned receipt UUID to publication',
    (tester) async {
      api.confirmations.clear();
      await open(tester);
      await tap(tester, 'alignment-listened-0');
      await tap(tester, 'alignment-accept-0');
      final confirmation = api.writes.single;
      await tester.drag(
        find.byKey(const ValueKey('alignment-review-list')),
        const Offset(0, 600),
      );
      await tester.pumpAndSettle();
      await tap(tester, 'create-alignment-course');
      expect(api.writes.last.payload['confirmation_request_ids'], [
        confirmation.id,
      ]);
      expect(api.writes.last.payload.keys, containsAll(['binding', 'now_ms']));
      expect(workspace.materialId, 'derived-course');
    },
    skip: !Platform.isWindows,
  );

  test('publication waits for audition disposal and keeps the old course until the saved result', () async {
    final device = _Device();
    await workspace.close();
    workspace.dispose();
    workspace =
        WorkspaceController(
            api: api,
            root: root,
            outbox: outbox,
            createAuditionDevice: (_, _) => device,
          )
          ..ready = true
          ..course = {'material_id': 'original-reading', 'reading_only': true};
    await workspace.openAlignmentAudition(_binding, 0);
    api.createGate = Completer<dynamic>();
    final future = workspace.createAlignmentCourse({
      'binding': _binding,
      'confirmation_request_ids': [_accepted],
      'now_ms': 123,
    });
    await Future<void>.delayed(Duration.zero);
    expect(device.disposals, 1);
    expect(api.writes, isEmpty);
    expect(workspace.materialId, 'original-reading');
    device.gate.complete();
    for (var turn = 0; turn < 100 && api.writes.isEmpty; turn++) {
      await Future<void>.delayed(Duration.zero);
    }
    expect(api.writes, hasLength(1));
    expect(workspace.materialId, 'original-reading');
    api.createGate!.complete(api.receipt(api.writes.single));
    await future;
    expect(workspace.materialId, 'derived-course');
  });

  test(
    'cold outbox retry opens the result despite the controller busy gate',
    () async {
      await workspace.close();
      workspace.dispose();
      outbox = RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => '019a0000-0000-7000-8000-000000008200',
      );
      workspace = WorkspaceController(api: api, root: root, outbox: outbox)
        ..ready = true
        ..course = {'material_id': 'original-reading', 'reading_only': true};
      api.failCreate = true;
      final payload = {
        'binding': _binding,
        'confirmation_request_ids': [_accepted],
        'now_ms': 123,
      };
      await expectLater(
        workspace.createAlignmentCourse(payload),
        throwsStateError,
      );
      final pending = (await outbox.pending()).single;
      await workspace.close();
      workspace.dispose();
      workspace =
          WorkspaceController(
              api: api,
              root: root,
              outbox: RequestOutbox(
                outbox.directory,
                newId: () => throw StateError('No new UUID'),
              ),
            )
            ..ready = true
            ..course = {
              'material_id': 'original-reading',
              'reading_only': true,
            };
      api.failCreate = false;
      await workspace.retry(pending);
      expect(api.writes.last.id, pending.id);
      expect(api.writes.last.payload, payload);
      expect(workspace.materialId, 'derived-course');
    },
  );

  test('native route preserves the pending UUID before any native operation or service gate', () async {
    final calls = <Map<String, dynamic>>[];
    final native = NativeWorkspaceApi(
      platformIsAndroid: false,
      beginNativeOperation: ({required requestId}) async =>
          throw StateError('No native operation'),
      readCommand: (command) async {
        calls.add(command);
        return {'material_id': 'derived'};
      },
    );
    final pending = PendingWrite(
      'original-publication-uuid',
      'create_alignment_course',
      {
        'binding': _binding,
        'confirmation_request_ids': [_accepted],
        'now_ms': 123,
      },
      999,
    );
    await native.write(pending);
    expect(calls.single, {
      'queue_create_alignment_course': {
        'request': {...pending.payload, 'request_id': pending.id},
      },
    });
  });
}
