import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

Map<String, dynamic> event(int seq) => {
  'seq': seq,
  'event': {'kind': 'task_stage_changed', 'stage': 'segment', 'percent': seq},
};

class EventsApi implements WorkspaceApi, WorkspaceEventSource {
  final subscriptions = <int>[];
  final streams = <StreamController<List<Map<String, dynamic>>>>[];
  final cursors = <int>[];
  final log = <Map<String, dynamic>>[];
  int cancellations = 0;
  bool failSubscription = false;
  Completer<List<Map<String, dynamic>>>? delayedPoll;
  Completer<Map<String, dynamic>>? delayedQueue;
  int queueReads = 0;
  @override
  Stream<List<Map<String, dynamic>>> subscribeEvents(int afterSequence) {
    subscriptions.add(afterSequence);
    if (failSubscription) throw StateError('transport unavailable');
    final stream = StreamController<List<Map<String, dynamic>>>(
      sync: true,
      onCancel: () => cancellations++,
    );
    streams.add(stream);
    return stream.stream;
  }

  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite request) async =>
      throw UnimplementedError();
  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (command['events_since'] case final Map value) {
      final cursor = value['seq'] as int;
      cursors.add(cursor);
      if (delayedPoll != null) return delayedPoll!.future;
      return log.where((v) => (v['seq'] as int) > cursor).toList();
    }
    if (command.containsKey('queue_snapshot')) {
      queueReads++;
      return delayedQueue?.future ?? {'jobs': <dynamic>[], 'queue_depth': 0};
    }
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': 0.9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    return <dynamic>[];
  }
}

Future<void> eventually(bool Function() predicate) async {
  final limit = DateTime.now().add(const Duration(seconds: 4));
  while (!predicate()) {
    if (DateTime.now().isAfter(limit)) {
      fail('Expected event transport transition');
    }
    await Future<void>.delayed(const Duration(milliseconds: 10));
  }
}

void main() {
  late Directory root;
  late EventsApi api;
  late WorkspaceController controller;
  var disposed = false;
  setUp(() async {
    root = await Directory('build/workspace-event-tests')
        .create(recursive: true);
    root = await root.createTemp('events-');
    api = EventsApi();
    disposed = false;
    controller = WorkspaceController(
      api: api,
      root: root,
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () => 'unused',
      ),
    );
    await controller.start();
    expect(controller.ready, isTrue);
    expect(api.subscriptions, [0]);
  });
  tearDown(() async {
    if (!disposed) controller.dispose();
    for (final stream in api.streams) {
      await stream.close();
    }
    await root.delete(recursive: true);
  });

  test(
    'healthy push merges original sequence and avoids business-log polling',
    () async {
      api.streams.single.add([]); // An idle batch is not a business event.
      expect(controller.events, isEmpty);
      api.streams.single.add([event(1), event(2)]);
      api.streams.single.add([event(1), event(2)]);
      await Future<void>.delayed(const Duration(milliseconds: 350));
      expect(controller.events, [event(1), event(2)]);
      expect(api.cursors, isEmpty);
    },
  );

  test('disconnected stream pulls only unseen events and reconnects at that cursor', () async {
    api.streams.single.add([event(1)]);
    api.log.addAll([event(1), event(2), event(3)]);
    api.streams.single.addError(StateError('disconnected'));
    await eventually(() => controller.events.length == 3);
    expect(api.cursors.first, 1);
    expect(controller.events, [event(1), event(2), event(3)]);
    await eventually(() => api.streams.length == 2);
    expect(api.subscriptions, [0, 3]);
    api.streams.last.add([event(3), event(4)]);
    final before = api.cursors.length;
    await Future<void>.delayed(const Duration(milliseconds: 350));
    expect(controller.events, [event(1), event(2), event(3), event(4)]);
    expect(api.cursors.length, before);
    expect(api.cancellations, 1);
  });

  test(
    'dispose cancels subscription and ignores a delayed fallback response',
    () async {
      api.streams.single.add([event(1)]);
      final pending = Completer<List<Map<String, dynamic>>>();
      api.delayedPoll = pending;
      final poll = controller.pollEvents();
      await eventually(() => api.cursors.isNotEmpty);
      controller.dispose();
      disposed = true;
      pending.complete([event(2)]);
      await poll;
      api.streams.single.add([event(3)]);
      expect(api.cancellations, 1);
      expect(controller.events, [event(1)]);
      await Future<void>.delayed(const Duration(milliseconds: 350));
      expect(api.subscriptions, [0]);
      expect(api.cursors, [1]);
    },
  );

  test(
    'subscription setup failure keeps incremental fallback usable',
    () async {
      controller.dispose();
      api.failSubscription = true;
      controller = WorkspaceController(
        api: api,
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => 'unused',
        ),
      );
      await controller.start();
      expect(controller.ready, isTrue);
      api.log.add(event(1));
      await eventually(() => controller.events.length == 1);
      expect(api.cursors.first, 0);
      api.failSubscription = false;
      await eventually(() => api.streams.length == 2);
      expect(api.subscriptions, [0, 0, 1]);
      api.streams.last.add([event(1), event(2)]);
      expect(controller.events, [event(1), event(2)]);
    },
  );
  test(
    'slow queue reads are not starved by background ticks or stream batches',
    () async {
      controller.dispose();
      controller = WorkspaceController(
        api: api,
        root: root,
        outbox: RequestOutbox(
          Directory('${root.path}/outbox'),
          newId: () => 'unused',
        ),
        queueProcessing: true,
      );
      await controller.start();
      api.streams.last.add([]);
      final before = api.queueReads;
      final background = Completer<Map<String, dynamic>>();
      api.delayedQueue = background;
      api.streams.last.add([event(1)]);
      try {
        await Future<void>.delayed(const Duration(milliseconds: 600));
        expect(api.queueReads, before + 1);
      } finally {
        background.complete({
          'jobs': [
            {'request_id': 'original', 'state': 'active'},
          ],
          'queue_depth': 1,
        });
        await Future<void>.delayed(Duration.zero);
      }
      await eventually(() => controller.queueDepth == 1);
      final explicit = Completer<Map<String, dynamic>>();
      api.delayedQueue = explicit;
      final nextBefore = api.queueReads;
      final read = controller.refreshProcessing();
      try {
        api.streams.last.add([event(2)]);
        api.streams.last.add([event(3)]);
        await Future<void>.delayed(const Duration(milliseconds: 350));
        expect(api.queueReads, nextBefore + 1);
      } finally {
        explicit.complete({
          'jobs': [
            {'request_id': 'original', 'state': 'completed'},
          ],
          'queue_depth': 0,
        });
        await read;
      }
      expect(controller.processingJobs.single['state'], 'completed');
      expect(controller.queueDepth, 0);
    },
  );
}
