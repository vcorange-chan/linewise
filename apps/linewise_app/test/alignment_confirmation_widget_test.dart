import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/alignment_review.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';

const _id = '019a0000-0000-7000-8000-000000007001';
Map<String, dynamic> _candidate({bool eligible = true}) => {
  'sentence_index': 0,
  'text': 'A complete original sentence.',
  'start_ms': 123,
  'end_ms': 912,
  'low_word_indices': [2],
  'issues': eligible ? <String>[] : ['low_end_anchor'],
  'eligible_for_listening_confirmation': eligible,
};
Map<String, dynamic> _view({bool playing = false}) => {
  'material_id': 'alignment-audition:1',
  'generation': 1,
  'playing': playing,
  'position_ms': 123,
  'seek_ms': 123,
  'play_until_ms': 912,
  'progress_dirty': false,
};

class _MemoryOutbox extends RequestOutbox {
  _MemoryOutbox()
    : super(Directory('unused-audition-widget'), newId: () => 'unused');
  PendingWrite? intent;
  int ids = 0;

  @override
  Future<PendingWrite> begin(
    String route,
    Map<String, dynamic> payload, {
    WriteReceiptKind receiptKind = WriteReceiptKind.businessResult,
    String? displayName,
    String? defaultDisplayName,
  }) async {
    if (intent != null && jsonEncode(intent!.payload) == jsonEncode(payload)) {
      return intent!;
    }
    return intent = PendingWrite(
      'human-${++ids}',
      route,
      payload,
      123,
      displayName: displayName,
      defaultDisplayName: defaultDisplayName,
    );
  }

  @override
  Future<CompletedWrite?> completion(PendingWrite request) async => null;
  @override
  Future<void> finish(PendingWrite request, {dynamic result}) async =>
      intent = null;
}

class _Device implements PlaybackDevice {
  _Device(this.event);
  final Future<void> Function(PlaybackDeviceEvent) event;
  int disposals = 0;
  Completer<void>? closeGate;
  @override
  Future<void> apply(Map<String, dynamic> view) async {}
  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() {
    disposals++;
    return closeGate?.future ?? Future<void>.value();
  }
}

class _Api implements WorkspaceApi {
  bool eligible = true;
  bool failSave = false;
  bool playing = false;
  final writes = <PendingWrite>[];
  final queries = <Map<String, dynamic>>[];
  final confirmations = <Map<String, dynamic>>[];
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    switch (command.keys.single) {
      case 'queue_alignment_review':
        return {
          'request_id': _id,
          'status': 'available',
          'report_sha256': 'a' * 64,
          'pcm_sha256': 'b' * 64,
          'sentences_sha256': 'c' * 64,
          'confirmations': confirmations,
          'review': {
            'recipe': 'sentence-timing-review-v1',
            'word_count': 5,
            'low_word_count': 1,
            'sentences': [_candidate(eligible: eligible)],
          },
        };
      case 'queue_alignment_audition_open':
        final request = command.values.single as Map;
        return {
          'binding': request['binding'],
          'candidate': _candidate(eligible: eligible),
          'view': _view(),
        };
      case 'queue_alignment_audition_intent':
        final intent = (command.values.single as Map)['intent'] as Map;
        if (intent.containsKey('play')) playing = true;
        if (intent.containsKey('pause') || intent.containsKey('ended')) {
          playing = false;
        }
        return _view(playing: playing);
      case 'queue_alignment_audition_close':
        return {'closed': true};
    }
    throw StateError('Unexpected query');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (failSave) throw StateError('save failed');
    final result = {
      'request': {...request.payload, 'request_id': request.id},
      'confirmation_recipe': 'sentence-timing-confirmation-v1',
      'word_timing_verified': false,
    };
    confirmations.add(result);
    return result;
  }

  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(Map<String, dynamic> c, Map<String, String> s) async =>
      throw StateError('No provider preflight');
}

Future<void> _tap(WidgetTester tester, String key) async {
  final finder = find.byKey(ValueKey(key));
  await tester.ensureVisible(finder);
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

void main() {
  late _Api api;
  late _MemoryOutbox outbox;
  late WorkspaceController workspace;
  late List<_Device> devices;
  setUp(() {
    api = _Api();
    outbox = _MemoryOutbox();
    devices = [];
    workspace = WorkspaceController(
      api: api,
      root: Directory('unused-audition-widget'),
      outbox: outbox,
      createAuditionDevice: (event, _) {
        final device = _Device(event);
        devices.add(device);
        return device;
      },
    )..ready = true;
  });
  tearDown(() => workspace.dispose());

  Future<void> open(WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => Scaffold(
            body: TextButton(
              onPressed: () => showAlignmentReview(context, workspace, _id),
              child: const Text('open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
  }

  testWidgets(
    'EOF never attests listening; only checked eligible accept writes exact candidate',
    (tester) async {
      await open(tester);
      FilledButton accept() =>
          tester.widget(find.byKey(const ValueKey('alignment-accept-0')));
      expect(accept().onPressed, isNull);
      await _tap(tester, 'audition-play-0');
      await devices.single.event(
        PlaybackDeviceEvent.ended(PlaybackBinding.fromView(_view())!),
      );
      await tester.pumpAndSettle();
      expect(accept().onPressed, isNull);
      expect(api.writes, isEmpty);
      await _tap(tester, 'alignment-listened-0');
      expect(accept().onPressed, isNotNull);
      await _tap(tester, 'alignment-accept-0');
      expect(api.writes, hasLength(1));
      expect(api.writes.single.route, 'confirm_sentence_timing');
      expect(api.writes.single.payload['start_ms'], 123);
      expect(api.writes.single.payload['end_ms'], 912);
      expect(api.writes.single.payload['listened'], true);
      expect(api.writes.single.payload['decision'], 'accept');
      expect(
        api.writes.single.payload['binding'],
        containsPair('pcm_sha256', 'b' * 64),
      );
      expect(find.text('已保存：试听认为句界完整。'), findsOneWidget);
      expect(devices.single.disposals, 0);
      await _tap(tester, 'close-alignment-review');
      expect(devices.single.disposals, 1);
    },
  );

  testWidgets(
    'an ineligible candidate remains audible diagnostically but cannot be accepted',
    (tester) async {
      api.eligible = false;
      await open(tester);
      await _tap(tester, 'audition-play-0');
      await _tap(tester, 'alignment-listened-0');
      final accept = tester.widget<FilledButton>(
        find.byKey(const ValueKey('alignment-accept-0')),
      );
      expect(accept.onPressed, isNull);
      expect(devices, hasLength(1));
      await _tap(tester, 'alignment-reject-0');
      expect(api.writes.single.payload['decision'], 'reject');
      await _tap(tester, 'close-alignment-review');
    },
  );

  testWidgets(
    'reject can be unlistened and failed save retries the original UUID/time',
    (tester) async {
      api.failSave = true;
      await open(tester);
      await _tap(tester, 'alignment-reject-0');
      expect(api.writes.single.payload['listened'], false);
      final first = api.writes.single;
      api.failSave = false;
      await _tap(tester, 'alignment-retry-save-0');
      expect(api.writes, hasLength(2));
      expect(api.writes.last.id, first.id);
      expect(api.writes.last.payload, first.payload);
      expect(outbox.ids, 1);
      await _tap(tester, 'close-alignment-review');
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
      expect(find.text('已保存：此候选有问题。'), findsOneWidget);
      expect(api.writes, hasLength(2));
      expect(devices, isEmpty);
      await _tap(tester, 'close-alignment-review');
    },
  );

  testWidgets(
    'system back waits for real preview cleanup and does not resume any course',
    (tester) async {
      await open(tester);
      await _tap(tester, 'audition-play-0');
      final closing = Completer<void>();
      devices.single.closeGate = closing;
      await tester.binding.handlePopRoute();
      await tester.pump();
      expect(
        find.byKey(const ValueKey('alignment-review-dialog')),
        findsOneWidget,
      );
      expect(devices.single.disposals, 1);
      closing.complete();
      await tester.pumpAndSettle();
      expect(
        find.byKey(const ValueKey('alignment-review-dialog')),
        findsNothing,
      );
      expect(api.queries.any((v) => v.containsKey('playback')), false);
      expect(api.writes, isEmpty);
    },
  );
}
