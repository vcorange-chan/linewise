import 'dart:async';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/playback_events.dart';

const _binding = <String, dynamic>{
  'source_request_id': '019a0000-0000-7000-8000-000000007001',
  'report_sha256': 'report-hash',
  'pcm_sha256': 'pcm-hash',
  'sentences_sha256': 'sentences-hash',
  'review_recipe': 'sentence-timing-review-v1',
};

Map<String, dynamic> _view({
  int generation = 1,
  int index = 0,
  bool playing = false,
  String id = 'alignment-audition:1',
}) => {
  'material_id': id,
  'generation': generation,
  'sentence_id': index + 1,
  'mode': 'intensive',
  'playing': playing,
  'rate': 1.0,
  'position_ms': index * 1000,
  'seek_ms': index * 1000,
  'play_until_ms': index * 1000 + 900,
  'audio_path': 'owned/course.pcm.wav',
  'progress_dirty': false,
};

class _Device implements PlaybackDevice {
  final applied = <Map<String, dynamic>>[];
  Future<void> Function(Map<String, dynamic>)? applyHook;
  final Future<void> Function(PlaybackDeviceEvent)? event;
  int disposals = 0;
  Completer<void>? disposeGate;
  _Device({this.event});

  @override
  Future<void> apply(Map<String, dynamic> value) async {
    applied.add(Map.from(value));
    await applyHook?.call(value);
  }

  @override
  Widget buildVideo() => const SizedBox();

  @override
  Future<void> dispose() {
    disposals++;
    return disposeGate?.future ?? Future<void>.value();
  }
}

class _Api implements WorkspaceApi {
  final queries = <Map<String, dynamic>>[];
  final writes = <PendingWrite>[];
  Future<dynamic> Function(Map<String, dynamic>)? queryHook;
  Future<dynamic> Function(PendingWrite)? writeHook;
  int generation = 1;
  int selected = 0;
  bool playing = false;
  bool mainDirty = false;

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    queries.add(command);
    if (queryHook != null) return queryHook!(command);
    final route = command.keys.single;
    final payload = command[route] as Map;
    switch (route) {
      case 'playback':
        return {..._view(id: 'existing-course'), 'progress_dirty': mainDirty};
      case 'queue_alignment_audition_open':
        selected = payload['sentence_index'] as int;
        return {
          'binding': _binding,
          'candidate': {'sentence_index': selected},
          'view': _view(index: selected),
        };
      case 'queue_alignment_audition_select':
        selected = payload['sentence_index'] as int;
        playing = false;
        generation++;
        return _view(index: selected, generation: generation);
      case 'queue_alignment_audition_intent':
        final intent = payload['intent'] as Map;
        if (intent.containsKey('play')) playing = true;
        if (intent.containsKey('pause') || intent.containsKey('ended')) {
          playing = false;
        }
        return _view(index: selected, generation: generation, playing: playing);
      case 'queue_alignment_audition_close':
        return {'audition_id': payload['audition_id'], 'closed': true};
    }
    throw StateError('Unexpected query $route');
  }

  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    return writeHook?.call(request) ?? {'saved': true};
  }

  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(Map<String, dynamic> c, Map<String, String> s) async {}
}

Future<void> _turn() => Future<void>.delayed(Duration.zero);

void main() {
  late Directory root;
  late _Api api;
  late _Device mainDevice;
  late List<_Device> previews;
  late WorkspaceController workspace;
  var id = 0;
  setUp(() async {
    root = await Directory.systemTemp.createTemp('linewise-audition-');
    api = _Api();
    mainDevice = _Device();
    previews = [];
    workspace = WorkspaceController(
      api: api,
      root: root,
      device: mainDevice,
      createAuditionDevice: (event, error) {
        final device = _Device(event: event);
        previews.add(device);
        return device;
      },
      outbox: RequestOutbox(
        Directory('${root.path}/outbox'),
        newId: () =>
            '019a0000-0000-7000-8000-${(++id).toString().padLeft(12, '0')}',
      ),
    )..ready = true;
    workspace.course = {'material_id': 'existing-course', 'sentences': []};
    workspace.playback = _view(id: 'existing-course', playing: true);
  });
  tearDown(() async {
    await workspace.close();
    workspace.dispose();
    await root.delete(recursive: true);
  });

  test(
    'preview waits for confirmed main pause, without a bookmark flush',
    () async {
      final pause = Completer<void>();
      mainDevice.applyHook = (_) => pause.future;
      final opened = workspace.openAlignmentAudition(_binding, 0);
      await _turn();
      expect(api.queries.map((v) => v.keys.single), ['playback']);
      expect(previews, isEmpty);
      pause.complete();
      final owner = await opened;
      expect(mainDevice.applied.single['playing'], false);
      expect(previews.single.applied.single['playing'], false);
      await owner.intent({'play': <String, dynamic>{}});
      expect(previews.single.applied.last['playing'], true);
      expect(workspace.playback!['playing'], false);
      expect(api.writes, isEmpty);
      expect(await Directory('${root.path}/outbox').exists(), false);
    },
  );

  test(
    'audition retains dirty main progress without waiting for its write',
    () async {
      api.mainDirty = true;
      final writing = Completer<void>();
      final saved = Completer<Map<String, dynamic>>();
      api.writeHook = (request) {
        expect(request.route, 'save_playback');
        writing.complete();
        return saved.future;
      };
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      await writing.future;
      expect(previews.single.applied, hasLength(1));
      expect(owner.closed, false);
      expect(await workspace.outbox.pending(), hasLength(1));
      saved.complete({'saved': true});
      await workspace.flushPlaybackProgress();
    },
  );

  test('a failed main pause cannot open or start a preview', () async {
    mainDevice.applyHook = (_) => Future.error(StateError('pause unconfirmed'));
    await expectLater(
      workspace.openAlignmentAudition(_binding, 0),
      throwsStateError,
    );
    expect(previews, isEmpty);
    expect(api.queries.map((v) => v.keys.single), ['playback']);
  });

  test(
    'select reuses one device and stale selection cannot replace a newer range',
    () async {
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      final delayed = Completer<Map<String, dynamic>>();
      api.queryHook = (command) async {
        final route = command.keys.single;
        final value = command[route] as Map;
        if (route == 'queue_alignment_audition_select') {
          if (value['sentence_index'] == 1) return delayed.future;
          return _view(index: 2, generation: 3);
        }
        if (route == 'queue_alignment_audition_close') return {'closed': true};
        throw StateError('Unexpected $route');
      };
      final first = workspace.openAlignmentAudition(_binding, 1);
      await _turn();
      await workspace.openAlignmentAudition(_binding, 2);
      delayed.complete(_view(index: 1, generation: 2));
      await first;
      expect(identical(workspace.alignmentAudition, owner), true);
      expect(previews, hasLength(1));
      expect(owner.view!['sentence_id'], 3);
      expect(previews.single.applied.last['sentence_id'], 3);
      final queries = api.queries.length;
      await previews.single.event!(
        const PlaybackDeviceEvent.ended(
          PlaybackBinding('alignment-audition:1', 2, 1900),
        ),
      );
      expect(api.queries.length, queries);
    },
  );

  test('close while open is pending closes its late identity without creating a device', () async {
    final delayed = Completer<Map<String, dynamic>>();
    api.queryHook = (command) async {
      switch (command.keys.single) {
        case 'playback':
          return _view(id: 'existing-course');
        case 'queue_alignment_audition_open':
          return delayed.future;
        case 'queue_alignment_audition_close':
          return {'closed': true};
      }
      throw StateError('Unexpected query');
    };
    final opening = workspace.openAlignmentAudition(_binding, 0);
    await _turn();
    final closing = workspace.closeAlignmentAudition();
    delayed.complete({'binding': _binding, 'candidate': {}, 'view': _view()});
    await opening;
    await closing;
    expect(previews, isEmpty);
    expect(api.queries.last, {
      'queue_alignment_audition_close': {'audition_id': 'alignment-audition:1'},
    });
  });

  test(
    'close invalidates a pending play reply and joins actual device disposal',
    () async {
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      final delayed = Completer<Map<String, dynamic>>();
      final disposed = Completer<void>();
      previews.single.disposeGate = disposed;
      api.queryHook = (command) async {
        if (command.containsKey('queue_alignment_audition_intent')) {
          return delayed.future;
        }
        return {'closed': true};
      };
      final play = owner.intent({'play': <String, dynamic>{}});
      await _turn();
      var finished = false;
      final closing = workspace.closeAlignmentAudition().then(
        (_) => finished = true,
      );
      expect(owner.closed, true);
      expect(previews.single.disposals, 1);
      delayed.complete(_view(playing: true));
      await play;
      await _turn();
      expect(finished, false);
      expect(
        previews.single.applied.where((v) => v['playing'] == true),
        isEmpty,
      );
      disposed.complete();
      await closing;
    },
  );

  test(
    'EOF uses the preview endpoint and never disposes inside its own callback',
    () async {
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      await owner.intent({'play': <String, dynamic>{}});
      final main = Map<String, dynamic>.from(workspace.playback!);
      await previews.single.event!(
        PlaybackDeviceEvent.ended(PlaybackBinding.fromView(owner.view!)!),
      );
      expect(owner.playing, false);
      expect(previews.single.disposals, 0);
      expect(workspace.playback, main);
      expect(api.writes, isEmpty);
      expect(api.queries.last.keys.single, 'queue_alignment_audition_intent');
    },
  );

  test(
    'background closes preview even though the main course is already paused',
    () async {
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      await owner.intent({'play': <String, dynamic>{}});
      await workspace.pauseForLifecycle();
      expect(owner.closed, true);
      expect(previews.single.disposals, 1);
      expect(workspace.alignmentAudition, isNull);
      expect(workspace.playback!['playing'], false);
      expect(api.writes, isEmpty);
    },
  );

  test(
    'main playback waits for preview disposal and closing does not resume it',
    () async {
      final owner = await workspace.openAlignmentAudition(_binding, 0);
      await owner.intent({'play': <String, dynamic>{}});
      final disposed = Completer<void>();
      previews.single.disposeGate = disposed;
      final before = mainDevice.applied.length;
      final mainPlay = workspace.playbackIntent({'play': <String, dynamic>{}});
      await _turn();
      expect(owner.closed, true);
      expect(mainDevice.applied.length, before);
      disposed.complete();
      await mainPlay;
      expect(mainDevice.applied.length, before + 1);
      expect(api.queries.last.keys.single, 'playback');
      expect(api.writes, isEmpty);
    },
  );

  test(
    'app close joins preview disposal instead of leaving it detached',
    () async {
      await workspace.openAlignmentAudition(_binding, 0);
      final disposed = Completer<void>();
      previews.single.disposeGate = disposed;
      var closed = false;
      final closing = workspace.close().then((_) => closed = true);
      await _turn();
      expect(previews.single.disposals, 1);
      expect(closed, false);
      disposed.complete();
      await closing;
    },
  );

  test(
    'main select then play both survive the shared audition cleanup barrier',
    () async {
      await workspace.openAlignmentAudition(_binding, 0);
      final disposed = Completer<void>();
      previews.single.disposeGate = disposed;
      final before = api.queries.length;
      final select = workspace.playbackIntent({
        'select': {'sentence_id': 'next'},
      });
      final play = workspace.playbackIntent({'play': <String, dynamic>{}});
      await _turn();
      disposed.complete();
      await Future.wait([select, play]);
      final intents = api.queries
          .skip(before)
          .where((value) => value.containsKey('playback'))
          .map((value) => (value['playback'] as Map)['intent']);
      expect(intents, [
        {
          'select': {'sentence_id': 'next'},
        },
        {'play': <String, dynamic>{}},
      ]);
    },
  );

  test('failed confirmation retains one durable UUID and immutable payload on retry', () async {
    final payload = <String, dynamic>{
      'binding': _binding,
      'sentence_index': 0,
      'start_ms': 0,
      'end_ms': 900,
      'decision': 'accept',
      'listened': true,
      'now_ms': 1790000000000,
    };
    api.writeHook = (_) => Future.error(StateError('transport failure'));
    await expectLater(
      workspace.confirmAlignmentTiming(payload),
      throwsStateError,
    );
    final pending = await workspace.outbox.pending();
    expect(pending, hasLength(1));
    api.writeHook = (_) async => {'saved': true};
    await workspace.confirmAlignmentTiming(payload);
    expect(api.writes, hasLength(2));
    expect(api.writes.first.id, api.writes.last.id);
    expect(api.writes.last.payload, payload);
    expect(await workspace.outbox.pending(), isEmpty);
    expect(api.queries, isEmpty);
  });

  test(
    'native confirmation bypasses beginOperation and forwards the outbox UUID',
    () async {
      final calls = <Map<String, dynamic>>[];
      final nativeApi = NativeWorkspaceApi(
        platformIsAndroid: false,
        beginNativeOperation: ({required requestId}) async => throw StateError(
          'confirmation must not enter the App operation gate',
        ),
        readCommand: (command) async {
          calls.add(command);
          return {'saved': true};
        },
      );
      final pending = PendingWrite('original-uuid', 'confirm_sentence_timing', {
        'binding': _binding,
        'listened': false,
        'decision': 'reject',
        'now_ms': 123,
      }, 999);
      await nativeApi.write(pending);
      expect(calls.single, {
        'queue_confirm_alignment_timing': {
          'request': {...pending.payload, 'request_id': pending.id},
        },
      });
    },
  );
}
