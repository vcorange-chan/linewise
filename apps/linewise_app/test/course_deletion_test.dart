import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/shell/nav_model.dart';
import 'package:linewise_app/src/workspace/client_runtime_log.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/course_library.dart';
import 'package:linewise_app/src/workspace/native_commands.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/ui.dart';

const _source = '019a0000-0000-7000-8000-000000009201';
const _child = '019a0000-0000-7000-8000-000000009202';
const _learning = '019a0000-0000-7000-8000-000000009203';
const _removal = '019a0000-0000-7000-8000-000000009204';
const _secondRemoval = '019a0000-0000-7000-8000-000000009205';
const _course = {
  'material_id': 'target',
  'display_name': '测试课程',
  'language': 'en',
  'sentence_count': 1,
  'reading_only': false,
};

class _Api implements WorkspaceApi {
  final calls = <String>[];
  final writes = <PendingWrite>[];
  List<Map<String, dynamic>> library = [
    Map.of(_course),
    {'material_id': 'other'},
  ];
  bool fail = false, replayed = false, failLibrary = false;
  int retainedUnownedFiles = 0;
  bool dirtyPause = false;
  Completer<void>? playbackSave;
  Completer<List<Map<String, dynamic>>>? nextLibraryRead;
  final libraryReadStarted = Completer<void>();
  final playbackSaveStarted = Completer<void>();
  List<String> retired = [_source];
  final reviews = <Map<String, dynamic>>[
    {'material_id': 'target', 'sentence_id': 'target-1'},
    {'material_id': 'other', 'sentence_id': 'other-1'},
  ];

  Map<String, dynamic> receipt(PendingWrite request) => {
    'request': {...request.payload, 'request_id': request.id},
    'effect': 'deleted_local',
    'retired_request_ids': retired,
    'retained_shared_evidence': true,
    'retained_unowned_files': retainedUnownedFiles,
    'replayed': replayed,
    'cleanup_pending': 0,
  };
  @override
  Future<dynamic> write(PendingWrite request) async {
    writes.add(request);
    calls.add('write:${request.id}');
    if (request.route == 'save_playback' && playbackSave != null) {
      playbackSaveStarted.complete();
      await playbackSave!.future;
      retired = [...retired, request.id];
      return <String, dynamic>{};
    }
    if (request.route != 'remove_course') throw StateError('Unexpected write');
    if (fail) throw StateError('controlled deletion rejection');
    if (!replayed) {
      library = library
          .where((item) => item['material_id'] != 'target')
          .toList();
      reviews.removeWhere((item) => item['material_id'] == 'target');
    }
    return receipt(request);
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    final key = command.keys.single;
    calls.add(key);
    switch (key) {
      case 'playback':
        return {
          'material_id': 'target',
          'playing': false,
          'audio_path': 'retained.wav',
          'progress_dirty': dirtyPause,
        };
      case 'library':
        if (nextLibraryRead case final held?) {
          nextLibraryRead = null;
          libraryReadStarted.complete();
          return held.future;
        }
        if (failLibrary) throw StateError('controlled refresh IO failure');
        return List.of(library);
      case 'learning_settings':
        return {'desired_retention': .9};
      case 'review_queue_summary':
        return {'entries': List.of(reviews)};
      case 'queue_snapshot':
        return {'jobs': <dynamic>[], 'queue_depth': 0};
      default:
        throw StateError('Unexpected query $key');
    }
  }

  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => throw StateError('Course deletion needs no service configuration');
}

class _Device implements PlaybackDevice {
  _Device(this.calls);
  final List<String> calls;
  final views = <Map<String, dynamic>>[];
  bool refusePause = false;
  Completer<void>? nextApply;
  final heldApplyStarted = Completer<void>();
  @override
  Future<void> apply(Map<String, dynamic> view) async {
    calls.add(view['audio_path'] == null ? 'detach' : 'native-pause');
    if (refusePause) throw const NativePauseUnconfirmed();
    views.add(Map.of(view));
    if (nextApply case final held?) {
      nextApply = null;
      heldApplyStarted.complete();
      await held.future;
    }
  }

  @override
  Widget buildVideo() => const SizedBox();
  @override
  Future<void> dispose() async {}
}

class _Log extends NoopClientRuntimeLog {
  final forgotten = <String>[];
  bool succeeds = true;
  @override
  Future<bool> forgetTask(String requestId) async {
    forgotten.add(requestId);
    return succeeds;
  }
}

class _Fixture {
  _Fixture(
    this.root,
    this.outbox,
    this.api,
    this.device,
    this.log,
    this.controller,
  );
  final Directory root;
  final RequestOutbox outbox;
  final _Api api;
  final _Device device;
  final _Log log;
  final WorkspaceController controller;
}

Future<void> _withFixture(
  Future<void> Function(_Fixture fixture) body, {
  Future<void> Function(File file)? deleteIntent,
}) async {
  final parent = await Directory('build/test-course-deletion')
      .create(recursive: true);
  final root = await parent.createTemp('case-');
  final ids = [_source, _child, _learning, _removal, _secondRemoval];
  final outbox = RequestOutbox(
    Directory('${root.path}/outbox'),
    newId: () => ids.removeAt(0),
    deleteIntent: deleteIntent,
  );
  await outbox.begin('queue_audio', {'source_path': 'original.wav'});
  await outbox.begin('confirm_sentence_timing', {
    'binding': {'source_request_id': _source},
  });
  await outbox.begin('dictation', {'material_id': 'other', 'input': 'keep'});
  final api = _Api();
  final device = _Device(api.calls);
  final log = _Log();
  final controller =
      WorkspaceController(
          api: api,
          root: root,
          outbox: outbox,
          device: device,
          runtimeLog: log,
          queueProcessing: true,
        )
        ..ready = true
        ..course = Map.of(_course)
        ..playback = {'material_id': 'target', 'playing': true}
        ..score = {'kept_until_success': true}
        ..library = List.of(api.library)
        ..reviews = List.of(api.reviews);
  try {
    await body(_Fixture(root, outbox, api, device, log, controller));
  } finally {
    controller.dispose();
    final base = await parent.resolveSymbolicLinks();
    final resolved = await root.resolveSymbolicLinks();
    if (!resolved.startsWith('$base${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped owned directory');
    }
    await root.delete(recursive: true);
  }
}

void main() {
  test('a library response admitted before deletion cannot restore the removed row', () async {
    await _withFixture((fixture) async {
      final stale = List<Map<String, dynamic>>.of(fixture.api.library);
      final held = Completer<List<Map<String, dynamic>>>();
      fixture.api.nextLibraryRead = held;
      final refresh = fixture.controller.refresh();
      await fixture.api.libraryReadStarted.future;
      await fixture.controller.removeCourse('target');
      expect(fixture.controller.library.single['material_id'], 'other');
      held.complete(stale);
      await refresh;
      expect(fixture.controller.library.single['material_id'], 'other');
      expect(fixture.controller.course, isNull);
      expect(
        fixture.controller.reviews.every(
          (entry) => entry['material_id'] != 'target',
        ),
        true,
      );
    });
  });
  testWidgets(
    'committed removal disappears from the rendered library without a manual refresh',
    (tester) async {
      await tester.runAsync(() async {
        await _withFixture((fixture) async {
          fixture.api.library = [Map.of(_course)];
          fixture.controller.library = List.of(fixture.api.library);
          final nav = ShellNav();
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: WorkspaceScope(
                  notifier: fixture.controller,
                  child: CourseLibrary(nav: nav),
                ),
              ),
            ),
          );
          expect(find.byKey(const ValueKey('course-target')), findsOneWidget);
          await fixture.controller.removeCourse('target');
          await tester.pump();
          expect(find.byKey(const ValueKey('course-target')), findsNothing);
          expect(find.text('还没有课程，先选择素材并点击“确认并开始制课”。'), findsOneWidget);
          await tester.pumpWidget(const SizedBox());
          nav.dispose();
        });
      });
    },
  );
  test('fresh successful deletion notifies the list before local receipt cleanup returns', () async {
    final cleanupStarted = Completer<void>();
    final releaseCleanup = Completer<void>();
    await _withFixture(
      (fixture) async {
        fixture.api.library = [Map.of(_course)];
        fixture.controller.library = List.of(fixture.api.library);
        fixture.controller.reviewSummary = {
          'entries': List.of(fixture.api.reviews),
        };
        var observedRemovedRow = false;
        fixture.controller.addListener(() {
          if (fixture.controller.library.isEmpty &&
              fixture.controller.course == null) {
            observedRemovedRow = true;
          }
        });
        var finished = false;
        final removal = fixture.controller
            .removeCourse('target')
            .then((_) => finished = true);
        try {
          await cleanupStarted.future.timeout(const Duration(seconds: 5));
          expect(finished, false);
          expect(fixture.controller.busy, true);
          expect(fixture.controller.library, isEmpty);
          expect(fixture.controller.course, isNull);
          expect(fixture.controller.playback, isNull);
          expect(fixture.controller.score, isNull);
          expect(fixture.controller.reviews.single['material_id'], 'other');
          expect(
            (fixture.controller.reviewSummary['entries'] as List)
                .single['material_id'],
            'other',
          );
          expect(
            observedRemovedRow,
            true,
            reason:
                'Mounted list listeners are notified before cleanup completes',
          );
          expect(
            fixture.api.calls,
            isNot(contains('library')),
            reason: 'Visible removal precedes the post-delete library query',
          );
        } finally {
          releaseCleanup.complete();
          await removal.timeout(const Duration(seconds: 5));
        }
      },
      deleteIntent: (file) async {
        if (file.path.endsWith('$_removal.json')) {
          cleanupStarted.complete();
          await releaseCleanup.future;
        }
        await file.delete();
      },
    );
  });
  test(
    'an older device reply cannot recreate a bookmark after course removal',
    () async {
      await _withFixture((fixture) async {
        final held = Completer<void>();
        fixture.device.nextApply = held;
        fixture.api
          ..dirtyPause = true
          ..playbackSave = (Completer<void>()..complete());
        final oldPlayback = fixture.controller.playbackIntent({
          'play': <String, dynamic>{},
        });
        await fixture.device.heldApplyStarted.future;
        await fixture.controller.removeCourse('target');
        final writesAfterRemoval = fixture.api.writes.length;
        held.complete();
        await oldPlayback;
        await fixture.controller.flushPlaybackProgress();
        expect(fixture.api.writes, hasLength(writesAfterRemoval));
        expect(fixture.controller.course, isNull);
        expect((await fixture.outbox.pending()).single.id, _learning);
      });
    },
  );
  test(
    'course removal drains the final pause bookmark before its backend receipt',
    () async {
      await _withFixture((fixture) async {
        fixture.api
          ..dirtyPause = true
          ..playbackSave = Completer<void>();
        final removal = fixture.controller.removeCourse('target');
        await fixture.api.playbackSaveStarted.future;
        expect(fixture.api.writes.map((item) => item.route), ['save_playback']);
        expect(fixture.controller.materialId, 'target');
        fixture.api.playbackSave!.complete();
        await removal;
        expect(fixture.api.writes.map((item) => item.route), [
          'save_playback',
          'remove_course',
        ]);
        expect(fixture.controller.course, isNull);
        expect((await fixture.outbox.pending()).single.id, _learning);
        expect(
          fixture.controller.pending.every(
            (item) => item.payload['material_id'] != 'target',
          ),
          true,
        );
      });
    },
  );

  test('successful deletion also clears an exact local bookmark never sent to Rust', () async {
    await _withFixture((fixture) async {
      final local = await fixture.outbox.begin('save_playback', {
        'material_id': 'target',
        'position_ms': 700,
      });
      expect(fixture.api.retired, isNot(contains(local.id)));
      await fixture.controller.removeCourse('target');
      expect(fixture.controller.course, isNull);
      expect((await fixture.outbox.pending()).single.id, _learning);
      expect(fixture.log.forgotten, contains(local.id));
      expect(
        await File('${fixture.outbox.directory.path}/${local.id}.deleted')
            .exists(),
        true,
      );
    });
  });
  test('after reimport an old deletion retry preserves the course while a new explicit deletion gets a new UUID', () async {
    await _withFixture(
      (fixture) async {
        await fixture.controller.removeCourse('target');
        final firstRequest = fixture.api.writes.single;
        expect(firstRequest.id, _removal);
        expect(fixture.controller.course, isNull);
        expect((await fixture.outbox.completed()).single.request.id, _removal);

        final reimported = {..._course, 'display_name': '主动重新导入的课程'};
        fixture.api.library = [
          reimported,
          {'material_id': 'other'},
        ];
        fixture.controller
          ..course = reimported
          ..playback = {'material_id': 'target', 'playing': true}
          ..score = {'new_course_answer': true}
          ..library = List.of(fixture.api.library);
        final nativeCalls = fixture.device.views.length;
        await fixture.controller.retry(firstRequest);
        expect(fixture.api.writes, hasLength(1));
        expect(fixture.device.views, hasLength(nativeCalls));
        expect(fixture.controller.course, same(reimported));
        expect(fixture.controller.playback!['playing'], true);
        expect(fixture.controller.score, {'new_course_answer': true});

        await fixture.controller.removeCourse('target');
        expect(fixture.api.writes.map((request) => request.id), [
          _removal,
          _secondRemoval,
        ]);
        expect(fixture.api.writes.last.payload['material_id'], 'target');
        expect(
          fixture.api.writes.last.payload['now_ms'],
          greaterThanOrEqualTo(firstRequest.payload['now_ms'] as int),
        );
        expect(fixture.controller.course, isNull);
        expect(fixture.controller.playback, isNull);
        expect(fixture.controller.score, isNull);
        expect(fixture.controller.library.single['material_id'], 'other');
        expect(fixture.controller.notice, '课程及其学习记录已删除，原文件保留。');
        expect((await fixture.outbox.pending()).single.id, _learning);
      },
      deleteIntent: (file) async {
        // A known first deletion can outlive its course when local receipt
        // cleanup is held. It must not capture a later explicit delete action.
        if (file.path.endsWith('$_removal.json')) {
          throw FileSystemException('controlled old receipt held', file.path);
        }
        await file.delete();
      },
    );
  });

  test(
    'retained external media count remains a successful deletion with no retry',
    () async {
      await _withFixture((fixture) async {
        fixture.api.retainedUnownedFiles = 3;
        await fixture.controller.removeCourse('target');
        expect(fixture.controller.course, isNull);
        expect(fixture.controller.playback, isNull);
        expect(fixture.controller.library.single['material_id'], 'other');
        expect(fixture.api.writes, hasLength(1));
        expect((await fixture.outbox.pending()).single.id, _learning);
        expect(
          fixture.controller.notice,
          '课程及其学习记录已删除，原文件保留。 另有 3 个外部或归属未确认的媒体文件保留。',
        );
        expect(fixture.controller.notice, isNot(contains('待清理')));
      });
    },
  );

  test('fresh removal confirms pause and detaches media before dispatch then clears only retired task records', () async {
    await _withFixture((fixture) async {
      await fixture.controller.removeCourse('target');
      expect(fixture.api.calls.take(4), [
        'playback',
        'native-pause',
        'detach',
        'write:$_removal',
      ]);
      expect(fixture.controller.course, isNull);
      expect(fixture.controller.playback, isNull);
      expect(fixture.controller.score, isNull);
      expect(fixture.controller.library.single['material_id'], 'other');
      expect(fixture.controller.reviews.single['material_id'], 'other');
      expect((await fixture.outbox.pending()).single.id, _learning);
      for (final id in [_source, _child]) {
        expect(
          await File('${fixture.outbox.directory.path}/$id.deleted').exists(),
          true,
        );
      }
      expect(fixture.log.forgotten.toSet(), {_source, _child});
      expect(
        await File('${fixture.outbox.directory.path}/$_removal.deleted')
            .exists(),
        false,
      );
      expect(fixture.controller.notice, '课程及其学习记录已删除，原文件保留。');
    });
  });

  test('unconfirmed pause retains course and original durable deletion request for a generic retry', () async {
    await _withFixture((fixture) async {
      fixture.device.refusePause = true;
      await fixture.controller.removeCourse('target');
      expect(fixture.api.writes, isEmpty);
      expect(fixture.controller.materialId, 'target');
      final pending = (await fixture.outbox.pending()).singleWhere(
        (item) => item.route == 'remove_course',
      );
      final originalPayload = Map.of(pending.payload);
      expect(pending.id, _removal);
      fixture.device.refusePause = false;
      await fixture.controller.retry(pending);
      expect(fixture.api.writes.single.id, _removal);
      expect(fixture.api.writes.single.payload, originalPayload);
      expect(fixture.controller.course, isNull);
      expect(fixture.device.views.last['audio_path'], isNull);
      expect(fixture.controller.notice, '课程及其学习记录已删除，原文件保留。');
    });
  });

  test('a rejected deletion keeps the list and retrying the button uses the same UUID and clock', () async {
    await _withFixture((fixture) async {
      fixture.api.fail = true;
      await fixture.controller.removeCourse('target');
      final first = fixture.api.writes.single;
      expect(fixture.controller.materialId, 'target');
      expect(fixture.controller.library.map((item) => item['material_id']), [
        'target',
        'other',
      ]);
      expect(fixture.log.forgotten, isEmpty);
      fixture.api.fail = false;
      await fixture.controller.removeCourse('target');
      expect(fixture.api.writes.last.id, first.id);
      expect(fixture.api.writes.last.payload, first.payload);
      expect(fixture.controller.course, isNull);
    });
  });

  for (final cached in [false, true]) {
    test(
      '${cached ? 'cached fresh receipt' : 'replayed shared receipt'} preserves a reimported current course without stopping it',
      () async {
        var blockReceiptCleanup = true;
        await _withFixture(
          (fixture) async {
            final pending = await fixture.outbox.begin('remove_course', {
              'material_id': 'target',
              'now_ms': 123,
            });
            if (cached) {
              await expectLater(
                fixture.outbox.finish(
                  pending,
                  result: fixture.api.receipt(pending),
                ),
                throwsA(isA<OutboxCleanupPending>()),
              );
              blockReceiptCleanup = false;
            } else {
              fixture.api.replayed = true;
            }
            final imported = fixture.controller.course;
            final newBookmark = await fixture.outbox.begin('save_playback', {
              'material_id': 'target',
              'position_ms': 500,
            });
            await fixture.controller.retry(pending);
            expect(
              (await fixture.outbox.pending()).map((item) => item.id),
              contains(newBookmark.id),
            );
            expect(fixture.controller.course, same(imported));
            expect(fixture.controller.playback!['playing'], true);
            expect(fixture.device.views, isEmpty);
            expect(fixture.api.writes, hasLength(cached ? 0 : 1));
            expect(fixture.controller.notice, '已确认此前的课程删除；重新导入的课程保留。');
            expect(fixture.controller.library.first['material_id'], 'target');
          },
          deleteIntent: (file) async {
            if (cached &&
                blockReceiptCleanup &&
                file.path.endsWith('$_removal.json')) {
              throw FileSystemException('controlled receipt held', file.path);
            }
            await file.delete();
          },
        );
      },
    );
  }

  test('refresh and local cleanup failures never replace a committed deletion with business failure', () async {
    await _withFixture((fixture) async {
      fixture.api.failLibrary = true;
      fixture.log.succeeds = false;
      await fixture.controller.removeCourse('target');
      expect(fixture.api.writes, hasLength(1));
      expect(fixture.controller.course, isNull);
      expect(fixture.controller.library.single['material_id'], 'other');
      expect(fixture.controller.notice, '课程已删除，原文件保留；部分本机记录或临时文件待清理。');
      expect((await fixture.outbox.pending()).single.id, _learning);
    });
  });

  test('native removal forwards the original UUID directly without beginning a native model operation', () async {
    final calls = <Map<String, dynamic>>[];
    final api = NativeWorkspaceApi(
      platformIsAndroid: false,
      beginNativeOperation: ({required requestId}) async =>
          throw StateError('No model operation'),
      readCommand: (command) async {
        calls.add(command);
        return {};
      },
    );
    final pending = PendingWrite(_removal, 'remove_course', {
      'material_id': 'target',
      'now_ms': 123,
    }, 456);
    await api.write(pending);
    expect(calls, [
      {
        'remove_course': {
          'material_id': 'target',
          'now_ms': 123,
          'request_id': _removal,
        },
      },
    ]);
  });

  testWidgets(
    'course removal requires explicit confirmation and cancel leaves the course untouched',
    (tester) async {
      final api = _Api();
      final workspace = _UiWorkspace(api);
      final nav = ShellNav();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: WorkspaceScope(
              notifier: workspace,
              child: CourseLibrary(nav: nav),
            ),
          ),
        ),
      );
      await tester.tap(find.byKey(const ValueKey('delete-course-target')));
      await tester.pumpAndSettle();
      expect(find.textContaining('学习/复习记录'), findsOneWidget);
      expect(find.textContaining('原始文件和其他课程保留'), findsOneWidget);
      expect(workspace.removed, isEmpty);
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(workspace.removed, isEmpty);
      await tester.tap(find.byKey(const ValueKey('delete-course-target')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('confirm-delete-course')));
      await tester.pumpAndSettle();
      expect(workspace.removed, ['target']);
      await tester.pumpWidget(const SizedBox());
      workspace.dispose();
      nav.dispose();
    },
  );
}

class _UiWorkspace extends WorkspaceController {
  _UiWorkspace(_Api api)
    : super(
        api: api,
        root: Directory('unused-course-deletion'),
        outbox: RequestOutbox(
          Directory('unused-course-deletion/outbox'),
          newId: () => _removal,
        ),
      ) {
    ready = true;
    library = [Map.of(_course)];
  }
  final removed = <String>[];
  @override
  Future<void> removeCourse(String id) async {
    removed.add(id);
  }
}
