import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/pages/study_page.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _request = '019a0000-0000-7000-8000-000000008601';
Map<String, dynamic> _course({String text = 'Original.'}) => {
  'material_id': 'course',
  'reading_only': false,
  'sentences': [
    {
      'sentence_id': 'first',
      'raw_text': 'First.',
      'clean_text': 'First.',
      'translation': null,
      'start_ms': 0,
      'end_ms': 900,
    },
    {
      'sentence_id': 'second',
      'raw_text': 'Original.',
      'clean_text': text,
      'translation': '已有译文',
      'start_ms': 1000,
      'end_ms': 2000,
    },
  ],
};
Map<String, dynamic> _view({
  bool playing = true,
  int generation = 8,
  String audio = 'clean.wav',
  String sentence = 'second',
  int position = 1675,
  int? seek,
}) => {
  'material_id': 'course',
  'sentence_id': sentence,
  'generation': generation,
  'position_ms': position,
  'seek_ms': seek,
  'playing': playing,
  'mode': 'intensive',
  'rate': 1.0,
  'audio_path': audio,
  'source_path': 'raw.wav',
  'play_until_ms': 2000,
  'duration_ms': 2500,
  'progress_dirty': false,
};
Map<String, dynamic> _job({
  bool media = true,
  bool completed = false,
  bool published = true,
}) => {
  'request_id': _request,
  'material_id': 'course',
  'state': completed ? 'completed' : 'active',
  'result': {'material_id': 'course'},
  'stage_progress': [
    if (published)
      {
        'stage': 'publish',
        'unit': 'batches',
        'completed': 1,
        'total': 1,
        'status': 'completed',
        'basis': 'whole_source',
      },
    if (media)
      {
        'stage': 'media',
        'unit': 'items',
        'completed': 1,
        'total': 1,
        'status': 'completed',
        'basis': 'received_input',
      },
    {
      'stage': 'translation',
      'unit': 'items',
      'completed': 2,
      'total': 2,
      'status': 'completed',
      'basis': 'received_input',
    },
  ],
};

class _Api implements WorkspaceApi {
  List<Map<String, dynamic>> jobs = [_job()];
  Map<String, dynamic> course = _course(text: 'Prepared.');
  Map<String, dynamic> snapshot = _view(seek: 1675);
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  Completer<Map<String, dynamic>>? snapshotGate, clockGate;
  final snapshotEntered = Completer<void>(), clockEntered = Completer<void>();
  int calls(String name) =>
      queries.where((query) => query.containsKey(name)).length;
  int get snapshots => queries
      .where(
        (query) =>
            query['playback'] is Map &&
            query['playback']['intent'].containsKey('snapshot'),
      )
      .length;
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => throw StateError('No provider calls');
  @override
  Future<dynamic> query(Map<String, dynamic> query) async {
    queries.add(query);
    if (query.containsKey('queue_snapshot')) {
      return {'jobs': jobs, 'queue_depth': 0};
    }
    if (query.containsKey('library')) {
      return jobs.isEmpty
          ? <dynamic>[]
          : [
              {'material_id': 'course', 'sentence_count': 2},
            ];
    }
    if (query.containsKey('course')) return course;
    if (query.containsKey('learning_settings')) {
      return {'desired_retention': .9};
    }
    if (query.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    if (query['playback'] case final Map command) {
      final intent = command['intent'] as Map;
      if (intent.containsKey('snapshot')) {
        if (!snapshotEntered.isCompleted) snapshotEntered.complete();
        final held = snapshotGate;
        snapshotGate = null;
        return held == null ? Map<String, dynamic>.from(snapshot) : held.future;
      }
      if (intent.containsKey('clock') && clockGate != null) {
        if (!clockEntered.isCompleted) clockEntered.complete();
        return clockGate!.future;
      }
      if (intent.containsKey('pause')) {
        snapshot = {
          ...snapshot,
          'playing': false,
          'generation': 9,
          'seek_ms': null,
        };
      } else if (intent['select'] case final Map select) {
        snapshot = {
          ...snapshot,
          'sentence_id': select['sentence_id'],
          'position_ms': 100,
          'generation': 9,
          'seek_ms': 100,
        };
      }
      return Map<String, dynamic>.from(snapshot);
    }
    throw StateError('Unexpected query $query');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    if (request.route != 'remove_course') {
      throw StateError('No processing writes');
    }
    jobs = [];
    return {
      'request': {...request.payload, 'request_id': request.id},
      'effect': 'deleted_local',
      'replayed': false,
      'retired_request_ids': [_request],
      'cleanup_pending': 0,
      'retained_shared_evidence': true,
      'retained_unowned_files': 0,
    };
  }
}

class _Device implements PlaybackDevice {
  final applied = <Map<String, dynamic>>[];
  Completer<void>? gate;
  final entered = Completer<void>();
  @override
  Future<void> apply(Map<String, dynamic> view) async {
    applied.add(view);
    final held = gate;
    gate = null;
    if (held != null) {
      if (!entered.isCompleted) entered.complete();
      await held.future;
    }
  }

  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() async {}
}

void main() {
  late Directory root;
  late _Api api;
  late _Device device;
  late WorkspaceController workspace;
  final callbacks = <Map<String, dynamic>>[];
  setUp(() async {
    root = await Directory.systemTemp.createTemp('linewise-media-sync-');
    api = _Api();
    device = _Device();
    callbacks.clear();
    workspace =
        WorkspaceController(
            api: api,
            root: root,
            device: device,
            queueProcessing: true,
            onPlayback: (view) async => callbacks.add(view),
            outbox: RequestOutbox(
              Directory('${root.path}/outbox'),
              newId: () => '019a0000-0000-7000-8000-000000008602',
            ),
          )
          ..ready = true
          ..course = _course()
          ..playback = _view(generation: 7, audio: 'raw.wav')
          ..score = {'answer': 'kept'};
  });
  tearDown(() async {
    workspace.dispose();
    await root.delete(recursive: true);
  });
  for (final playing in [true, false]) {
    test(
      'saved media synchronizes one course and ${playing ? "playing" : "paused"} projection at the same position',
      () async {
        workspace.playback = _view(
          generation: 7,
          audio: 'raw.wav',
          playing: playing,
        );
        api.snapshot = _view(playing: playing, seek: 1675);
        final score = workspace.score;
        await workspace.refreshProcessing();
        expect(workspace.sentences[1]['clean_text'], 'Prepared.');
        expect(workspace.playback!['audio_path'], 'clean.wav');
        expect(workspace.playback!['position_ms'], 1675);
        expect(workspace.playback!['playing'], playing);
        expect(workspace.score, same(score));
        expect(api.snapshots, 1);
        expect(device.applied.single['seek_ms'], 1675);
        await workspace.refreshProcessing();
        expect(api.snapshots, 1);
        expect(device.applied, hasLength(1));
      },
    );
  }
  test('translation-only completion still never snapshots or applies a player projection', () async {
    api.jobs = [_job(media: false)];
    final previous = workspace.playback;
    await workspace.refreshProcessing();
    expect(workspace.playback, same(previous));
    expect(api.snapshots, 0);
    expect(device.applied, isEmpty);
  });
  test('parent completion supplies the final media version after an earlier same media measurement', () async {
    await workspace.refreshProcessing();
    api.snapshot = _view(generation: 9, audio: 'final-clean.wav', seek: 1675);
    api.jobs = [_job(completed: true)];
    await workspace.refreshProcessing();
    await workspace.refreshProcessing();
    expect(api.snapshots, 2);
    expect(workspace.playback!['audio_path'], 'final-clean.wav');
  });
  test(
    'a completed nonbatch parent can synchronize its already-open course',
    () async {
      api.jobs = [_job(media: false, completed: true, published: false)];
      await workspace.refreshProcessing();
      expect(api.snapshots, 1);
      expect(workspace.playback!['audio_path'], 'clean.wav');
    },
  );
  test('a snapshot late after user pause cannot restart playback or overwrite the course version', () async {
    final held = Completer<Map<String, dynamic>>();
    api.snapshotGate = held;
    final previous = workspace.course;
    final sync = workspace.refreshProcessing();
    await api.snapshotEntered.future;
    await workspace.playbackIntent({'pause': <String, dynamic>{}});
    held.complete(_view(seek: 1675));
    await sync;
    expect(workspace.course, same(previous));
    expect(workspace.playback!['playing'], false);
    expect(device.applied.every((view) => view['playing'] != true), true);
    await workspace.refreshProcessing();
    expect(workspace.playback!['playing'], false);
    expect(workspace.sentences[1]['clean_text'], 'Prepared.');
  });
  test('user selection supersedes a held media snapshot', () async {
    final held = Completer<Map<String, dynamic>>();
    api.snapshotGate = held;
    final sync = workspace.refreshProcessing();
    await api.snapshotEntered.future;
    await workspace.playbackIntent({
      'select': {'sentence_id': 'first'},
    });
    held.complete(_view(seek: 1675));
    await sync;
    expect(workspace.playback!['sentence_id'], 'first');
    expect(workspace.playback!['position_ms'], 100);
    await workspace.refreshProcessing();
    expect(workspace.playback!['sentence_id'], 'first');
    expect(workspace.playback!['position_ms'], 100);
  });
  test(
    'a different current course cannot receive an old media snapshot',
    () async {
      final held = Completer<Map<String, dynamic>>();
      api.snapshotGate = held;
      final sync = workspace.refreshProcessing();
      await api.snapshotEntered.future;
      final other = {'material_id': 'other', 'sentences': <dynamic>[]};
      workspace.course = other;
      held.complete(_view(seek: 1675));
      await sync;
      expect(workspace.course, same(other));
      expect(device.applied, isEmpty);
    },
  );
  test('deletion fences an in-flight media version read', () async {
    final held = Completer<Map<String, dynamic>>();
    api.snapshotGate = held;
    final sync = workspace.refreshProcessing();
    await api.snapshotEntered.future;
    await workspace.removeCourse('course');
    final appliedBeforeReply = device.applied.length;
    held.complete(_view(seek: 1675));
    await sync;
    expect(workspace.course, isNull);
    expect(workspace.playback, isNull);
    expect(workspace.library, isEmpty);
    expect(device.applied.length, appliedBeforeReply);
  });
  test('old clocks are isolated during synchronization and cannot apply their late response', () async {
    final clock = Completer<Map<String, dynamic>>();
    api.clockGate = clock;
    final old = workspace.playbackEvent(
      const PlaybackDeviceEvent.clock(PlaybackBinding('course', 7, 2000), 1700),
    );
    await api.clockEntered.future;
    final held = Completer<Map<String, dynamic>>();
    api.snapshotGate = held;
    final sync = workspace.refreshProcessing();
    await api.snapshotEntered.future;
    await workspace.playbackEvent(
      const PlaybackDeviceEvent.ended(PlaybackBinding('course', 7, 2000)),
    );
    held.complete(_view(seek: 1675));
    await sync;
    clock.complete(_view(generation: 7, audio: 'raw.wav'));
    await old;
    expect(device.applied, hasLength(1));
    expect(workspace.playback!['audio_path'], 'clean.wav');
    expect(
      api.queries.where(
        (query) =>
            query['playback'] is Map &&
            query['playback']['intent'].containsKey('ended'),
      ),
      isEmpty,
    );
  });
  test('a late device completion does not forward the old playing callback after user pause', () async {
    final held = Completer<void>();
    device.gate = held;
    final sync = workspace.refreshProcessing();
    await device.entered.future;
    await workspace.playbackIntent({'pause': <String, dynamic>{}});
    held.complete();
    await sync;
    expect(workspace.playback!['playing'], false);
    expect(callbacks, hasLength(1));
    expect(callbacks.single['playing'], false);
  });
  testWidgets('media version update preserves current typed text and score', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(1100, 1400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: WorkspaceScope(notifier: workspace, child: const StudyPage()),
        ),
      ),
    );
    final input = find.byKey(const ValueKey('dictation-input'));
    await tester.ensureVisible(input);
    await tester.enterText(input, 'Unsubmitted answer');
    final score = workspace.score;
    await workspace.refreshProcessing();
    await tester.pumpAndSettle();
    expect(
      tester.widget<TextField>(input).controller!.text,
      'Unsubmitted answer',
    );
    expect(workspace.score, same(score));
    expect(workspace.currentSentence!['sentence_id'], 'second');
    expect(workspace.playback!['position_ms'], 1675);
    await tester.pumpWidget(const SizedBox());
  });
}
