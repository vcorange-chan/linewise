import 'dart:async';
import 'dart:io';
import 'dart:isolate';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

class _Api implements WorkspaceApi {
  var writes = 0;
  var refreshFails = false;
  final course = <String, dynamic>{
    'material_id': 'new-revision',
    'sentences': <dynamic>[],
  };
  @override
  Future<void> open(String path) async {}
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async {}
  @override
  Future<dynamic> write(PendingWrite request) async {
    writes++;
    return course;
  }

  @override
  Future<dynamic> query(Map<String, dynamic> command) async {
    if (refreshFails && command.containsKey('learning_settings')) {
      throw StateError('read unavailable after confirmed write');
    }
    if (command.containsKey('learning_settings')) {
      return {'desired_retention': .9};
    }
    if (command.containsKey('review_queue_summary')) {
      return {'entries': <dynamic>[]};
    }
    if (command.containsKey('course')) return course;
    return <dynamic>[];
  }
}

void main() {
  late Directory root;
  var sequence = 0;
  setUp(() async {
    root = await Directory('build/test-outbox-completion')
        .create(recursive: true);
    root = await root.createTemp('case-');
  });
  tearDown(() async => root.delete(recursive: true));
  String newId() => 'request-${sequence++}';

  test(
    'all instances serialize real directory admission and scan against cleanup',
    () async {
      final entered = Completer<void>(), release = Completer<void>();
      final first = RequestOutbox(
        root,
        newId: newId,
        deleteIntent: (file) async {
          entered.complete();
          await release.future;
          await file.delete();
        },
      );
      final second = RequestOutbox(Directory(root.absolute.path), newId: newId);
      final requests = await Future.wait([
        first.begin('review', {'same': true}),
        second.begin('review', {'same': true}),
      ]);
      expect(requests[0].id, requests[1].id);
      final finish = first.finish(
        requests.first,
        result: {'material_id': 'new'},
      );
      await entered.future;
      var scanned = false;
      final scan = second.pending().then((value) {
        scanned = true;
        return value;
      });
      await Future<void>.delayed(Duration.zero);
      expect(
        scanned,
        false,
        reason: 'A scan must not open an intent being deleted',
      );
      release.complete();
      await finish;
      expect(await scan, isEmpty);
    },
  );

  test('receipt survives cleanup failure and fresh isolate excludes only known completion', () async {
    var locked = true;
    final outbox = RequestOutbox(
      root,
      newId: newId,
      deleteIntent: (file) async {
        if (locked) throw FileSystemException('sharing violation', file.path);
        await file.delete();
      },
    );
    final completed = await outbox.begin('review', {'material_id': 'old'});
    final unknown = await outbox.begin('import', {'source_path': 'kept'});
    await expectLater(
      outbox.finish(completed, result: {'material_id': 'new'}),
      throwsA(isA<OutboxCleanupPending>()),
    );
    final path = root.absolute.path;
    final restored = await Isolate.run(() async {
      final fresh = RequestOutbox(Directory(path), newId: () => 'unused');
      return {
        'pending': (await fresh.pending()).map((value) => value.id).toList(),
        'completed': (await fresh.completed())
            .map(
              (value) => {
                'id': value.request.id,
                'persisted': value.receiptPersisted,
                'result': value.result,
              },
            )
            .toList(),
      };
    });
    expect(restored['pending'], [unknown.id]);
    expect(restored['completed'], [
      {
        'id': completed.id,
        'persisted': true,
        'result': {'material_id': 'new'},
      },
    ]);
    locked = false;
    await outbox.finish(completed, result: {'material_id': 'new'});
    await outbox.finish(completed, result: {'material_id': 'new'});
    expect((await outbox.pending()).map((value) => value.id), [unknown.id]);
    expect(await outbox.completed(), isEmpty);
    expect(await File('${root.path}/${unknown.id}.json').exists(), true);
  });

  test(
    'receipt publication failure stays explicit and retries journal IO only',
    () async {
      final outbox = RequestOutbox(root, newId: newId);
      final request = await outbox.begin('review', {});
      final obstruction = await Directory('${root.path}/${request.id}.ack.tmp')
          .create();
      await expectLater(
        outbox.finish(request, result: {'material_id': 'new'}),
        throwsA(isA<OutboxReceiptNotSaved>()),
      );
      expect((await outbox.completed()).single.receiptPersisted, false);
      expect(await outbox.pending(), isEmpty);
      expect((await outbox.completion(request))!.result, {
        'material_id': 'new',
      });
      await obstruction.delete();
      await outbox.finish(request, result: {'material_id': 'new'});
      expect(await outbox.completed(), isEmpty);
    },
  );

  test('controller applies confirmed revision and stale retry never calls API again', () async {
    var locked = true;
    final outbox = RequestOutbox(
      Directory('${root.path}/outbox'),
      newId: newId,
      deleteIntent: (file) async {
        if (locked) throw FileSystemException('sharing violation', file.path);
        await file.delete();
      },
    );
    final api = _Api();
    final controller = WorkspaceController(
      api: api,
      root: root,
      outbox: outbox,
    );
    addTearDown(controller.dispose);
    controller.course = {'material_id': 'old', 'sentences': <dynamic>[]};
    await controller.reviewSentence('old:0', 'restore');
    expect(controller.materialId, 'new-revision');
    expect(api.writes, 1);
    expect(controller.pending, isEmpty);
    final completed = controller.completedWrites.single;
    await controller.retry(completed.request);
    expect(
      api.writes,
      1,
      reason: 'A known response cannot be redispatched by a stale button',
    );
    locked = false;
    await controller.cleanupCompleted(completed);
    expect(api.writes, 1);
    expect(controller.completedWrites, isEmpty);
    expect(
      await outbox.completion(completed.request),
      isNull,
      reason: 'Successful cleanup must release the full result',
    );
    await controller.retry(completed.request);
    expect(
      api.writes,
      1,
      reason: 'Even after cache release, a stale button cannot redispatch',
    );
  });

  test(
    'confirmed revision stays applied when refreshing local projections fails',
    () async {
      final api = _Api()..refreshFails = true;
      final outbox = RequestOutbox(root, newId: newId);
      final controller = WorkspaceController(
        api: api,
        root: root,
        outbox: outbox,
      );
      addTearDown(controller.dispose);
      controller.course = {'material_id': 'old', 'sentences': <dynamic>[]};
      await controller.reviewSentence('old:0', 'restore');
      expect(controller.materialId, 'new-revision');
      expect(controller.notice, contains('文稿已保存'));
      expect(api.writes, 1);
      expect(await outbox.pending(), isEmpty);
    },
  );

  test(
    'real Windows deny-delete sharing lock leaves durable known result',
    () async {
      final outbox = RequestOutbox(root, newId: newId);
      final request = await outbox.begin('review', {});
      final ready = File('${root.path}/ready'),
          release = File('${root.path}/release');
      final script = File('${root.path}/hold.ps1');
      await script.writeAsString(r'''
param($target, $ready, $release)
$stream = [System.IO.File]::Open($target, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
try {
  [System.IO.File]::WriteAllText($ready, 'ready')
  while (-not [System.IO.File]::Exists($release)) { Start-Sleep -Milliseconds 10 }
} finally { $stream.Dispose() }
''');
      final process = await Process.start('powershell.exe', [
        '-NoProfile',
        '-NonInteractive',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        script.absolute.path,
        File('${root.path}/${request.id}.json').absolute.path,
        ready.absolute.path,
        release.absolute.path,
      ]);
      final stderr = process.stderr
          .transform(const SystemEncoding().decoder)
          .join();
      process.stdout.drain<void>();
      try {
        await (() async {
          while (!await ready.exists()) {
            await Future<void>.delayed(const Duration(milliseconds: 10));
          }
        })().timeout(const Duration(seconds: 10));
        await expectLater(
          outbox.finish(request, result: {'material_id': 'new'}),
          throwsA(isA<OutboxCleanupPending>()),
        );
        expect(await outbox.pending(), isEmpty);
        expect((await outbox.completed()).single.receiptPersisted, true);
      } finally {
        await release.writeAsString('release');
        final code = await process.exitCode.timeout(
          const Duration(seconds: 10),
          onTimeout: () {
            process.kill();
            return -1;
          },
        );
        expect(code, 0, reason: await stderr);
      }
      await outbox.finish(request, result: {'material_id': 'new'});
      expect(await outbox.completed(), isEmpty);
    },
    skip: !Platform.isWindows,
  );
}
