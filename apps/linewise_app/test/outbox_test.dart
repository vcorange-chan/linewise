import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

const _taskId = '019a0000-0000-7000-8000-000000008001';
const _learningId = '019a0000-0000-7000-8000-000000008002';

Future<void> _withCleanupRoot(Future<void> Function(Directory) test) async {
  final parent = await Directory('build/test-outbox').create(recursive: true);
  final root = await parent.createTemp('forget-');
  try {
    await test(root);
  } finally {
    final base = await parent.resolveSymbolicLinks();
    final target = await root.resolveSymbolicLinks();
    if (!target.startsWith('$base${Platform.pathSeparator}')) {
      throw StateError('Test cleanup escaped its own parent');
    }
    await root.delete(recursive: true);
  }
}

void main() {
  test(
    'deleted task IDs read only existing exact UUID fences without cleanup',
    () async {
      await _withCleanupRoot((root) async {
        final absent = Directory('${root.path}/not-created');
        expect(
          await RequestOutbox(absent, newId: () => _taskId).deletedTaskIds(),
          isEmpty,
        );
        expect(await absent.exists(), false);
        final outbox = RequestOutbox(root, newId: () => _taskId);
        expect(await outbox.forgetTask(_taskId), true);
        await File('${root.path}/$_taskId.deleted').delete();
        expect(await outbox.deletedTaskIds(), isEmpty);
        await File('${root.path}/$_taskId.deleted').writeAsString('{');
        await File('${root.path}/$_taskId.json').writeAsString('do not clean');
        await File('${root.path}/not-a-uuid.deleted').writeAsString('{}');
        await Directory('${root.path}/$_learningId.deleted').create();
        expect(await outbox.deletedTaskIds(), [_taskId]);
        expect(
          await File('${root.path}/$_taskId.json').readAsString(),
          'do not clean',
        );
        expect(await File('${root.path}/$_taskId.deleted').readAsString(), '{');
      });
    },
  );

  test('forget removes only the exact task files and known result after its durable marker', () async {
    await _withCleanupRoot((root) async {
      var blocked = true;
      var ids = 0;
      final outbox = RequestOutbox(
        root,
        newId: () => ids++ == 0 ? _taskId : _learningId,
        deleteIntent: (file) async {
          if (blocked) throw FileSystemException('held fixture', file.path);
          await file.delete();
        },
      );
      final task = await outbox.begin(
        'queue_audio',
        {'source_path': 'private.wav'},
        receiptKind: WriteReceiptKind.queueAdmission,
        displayName: 'Private name',
      );
      await outbox.begin('dictation', {'input': 'retained answer'});
      final unrelated = File('${root.path}/$_learningId.json');
      final originalLearningBytes = await unrelated.readAsBytes();
      await expectLater(
        outbox.finish(task, result: {'private_result': true}),
        throwsA(isA<OutboxCleanupPending>()),
      );
      await File('${root.path}/$_taskId.tmp').writeAsString('unfinished task');
      await File('${root.path}/$_taskId.ack.tmp')
          .writeAsString('unfinished result');
      blocked = false;
      expect(await outbox.forgetTask(_taskId), true);
      for (final suffix in ['.json', '.ack', '.tmp', '.ack.tmp']) {
        expect(await File('${root.path}/$_taskId$suffix').exists(), false);
      }
      expect(
        jsonDecode(await File('${root.path}/$_taskId.deleted').readAsString()),
        {'version': 1, 'request_id': _taskId},
      );
      expect(await outbox.completion(task), isNull);
      expect(await outbox.completed(), isEmpty);
      expect((await outbox.pending()).single.id, _learningId);
      expect(await unrelated.readAsBytes(), originalLearningBytes);
      await outbox.finish(task, result: {'late_result': true});
      expect(await File('${root.path}/$_taskId.ack').exists(), false);
    });
  });

  test('cold pending cleanup and a late finish respect the saved task deletion fence', () async {
    await _withCleanupRoot((root) async {
      final outbox = RequestOutbox(root, newId: () => _taskId);
      final task = await outbox.begin('queue_import', {
        'source_path': 'old.srt',
      }, receiptKind: WriteReceiptKind.queueAdmission);
      expect(await outbox.forgetTask(_taskId), true);
      // Simulate remaining files after a process exit; even malformed deleted
      // payloads must be skipped before their JSON parser can block other work.
      await File('${root.path}/$_taskId.json').writeAsString('{interrupted');
      await File('${root.path}/$_taskId.ack').writeAsString('{interrupted');
      final path = root.absolute.path;
      final request = task.toJson();
      final cold = await Isolate.run(() async {
        final restarted = RequestOutbox(Directory(path), newId: () => _taskId);
        final pending = await restarted.pending();
        final completed = await restarted.completed();
        await restarted.finish(
          PendingWrite.fromJson(request),
          result: {'late': true},
        );
        final repeated = await restarted.forgetTask(_taskId);
        return {
          'pending': pending.length,
          'completed': completed.length,
          'ack': await File('$path/$_taskId.ack').exists(),
          'json': await File('$path/$_taskId.json').exists(),
          'repeated': repeated,
        };
      });
      expect(cold, {
        'pending': 0,
        'completed': 0,
        'ack': false,
        'json': false,
        'repeated': true,
      });
    });
  });

  test('one failed task file remains pending while the other exact files and tasks proceed', () async {
    await _withCleanupRoot((root) async {
      var blocked = true;
      final visited = <String>[];
      final outbox = RequestOutbox(
        root,
        newId: () => _learningId,
        deleteIntent: (file) async {
          final name = file.uri.pathSegments.last;
          visited.add(name);
          if (name == '$_taskId.json' && blocked) {
            throw FileSystemException('sharing violation fixture', file.path);
          }
          await file.delete();
        },
      );
      await outbox.begin('rate', {'retained': true});
      for (final suffix in ['.json', '.ack', '.tmp', '.ack.tmp']) {
        await File('${root.path}/$_taskId$suffix')
            .writeAsString('private task evidence');
      }
      expect(await outbox.forgetTask(_taskId), false);
      expect(
        visited,
        containsAll([
          '$_taskId.json',
          '$_taskId.ack',
          '$_taskId.tmp',
          '$_taskId.ack.tmp',
        ]),
      );
      expect(await File('${root.path}/$_taskId.json').exists(), true);
      expect(await File('${root.path}/$_taskId.ack').exists(), false);
      expect((await outbox.pending()).single.id, _learningId);
      expect(await outbox.completed(), isEmpty);
      blocked = false;
      expect(await outbox.forgetTask(_taskId), true);
      expect(await File('${root.path}/$_taskId.json').exists(), false);
      expect((await outbox.pending()).single.id, _learningId);
    });
  });

  test(
    'forget rejects non-task UUID paths and cannot reuse a deleted UUID',
    () async {
      await _withCleanupRoot((root) async {
        final outbox = RequestOutbox(root, newId: () => _taskId);
        final retained = File('${root.path}/retained.txt');
        await retained.writeAsString('unrelated');
        for (final id in [
          '../retained',
          '$_taskId/../../retained',
          '019a0000-0000-4000-8000-000000008001',
          '$_taskId\n',
        ]) {
          await expectLater(outbox.forgetTask(id), throwsArgumentError);
        }
        expect(await retained.readAsString(), 'unrelated');
        final deletionId = Platform.isWindows ? _taskId.toUpperCase() : _taskId;
        expect(await outbox.forgetTask(deletionId), true);
        await expectLater(
          outbox.begin('queue_audio', {'fresh': true}),
          throwsFormatException,
        );
        expect(await File('${root.path}/$_taskId.json').exists(), false);
        expect(
          (await root.list().toList()).map(
            (file) => file.uri.pathSegments.last,
          ),
          containsAll(['retained.txt', '$deletionId.deleted']),
        );
      });
    },
  );

  test('default name restart reuses original metadata even if later selection changes its kind', () async {
    final parent = await Directory('build/test-outbox').create(recursive: true);
    final root = await parent.createTemp('defaults-');
    try {
      final outbox = RequestOutbox(root, newId: () => 'original-default');
      final original = await outbox.begin(
        'queue_audio',
        {'source_path': 'owned.wav'},
        receiptKind: WriteReceiptKind.queueAdmission,
        defaultDisplayName: '原始文件 中文.mp4',
      );
      final file = File('${root.path}/${original.id}.json');
      final bytes = await file.readAsBytes();
      final restarted = RequestOutbox(root, newId: () => 'must-not-be-created');
      final defaultRetry = await restarted.begin(
        original.route,
        Map.of(original.payload),
        receiptKind: original.receiptKind,
        defaultDisplayName: '后来选择.mp4',
      );
      final customRetry = await restarted.begin(
        original.route,
        Map.of(original.payload),
        receiptKind: original.receiptKind,
        displayName: '后来手动命名',
      );
      for (final retry in [defaultRetry, customRetry]) {
        expect(retry.id, original.id);
        expect(retry.defaultDisplayName, '原始文件 中文.mp4');
        expect(retry.displayName, isNull);
        expect(retry.toJson().containsKey('display_name'), false);
      }
      expect(await file.readAsBytes(), bytes);
      expect(
        (await restarted.pending()).single.defaultDisplayName,
        '原始文件 中文.mp4',
      );
    } finally {
      await root.delete(recursive: true);
    }
  });

  test('legacy explicit name JSON is unchanged and conflicting name metadata is rejected', () async {
    final legacy = <String, dynamic>{
      'id': 'legacy',
      'route': 'queue_import',
      'payload': {'source_path': 'old.txt'},
      'created_at': 1,
      'receipt_kind': 'queueAdmission',
      'display_name': '旧请求原名',
    };
    final old = PendingWrite.fromJson(legacy);
    expect(old.defaultDisplayName, isNull);
    expect(jsonEncode(old.toJson()), jsonEncode(legacy));
    expect(
      () => PendingWrite.fromJson({...legacy, 'default_display_name': '另一种名字'}),
      throwsFormatException,
    );
    final parent = await Directory('build/test-outbox').create(recursive: true);
    final root = await parent.createTemp('exclusive-');
    try {
      final outbox = RequestOutbox(
        root,
        newId: () => throw StateError('Must reject before UUID allocation'),
      );
      await expectLater(
        outbox.begin(
          'queue_import',
          {},
          displayName: 'custom',
          defaultDisplayName: 'default',
        ),
        throwsFormatException,
      );
      expect(await root.list().toList(), isEmpty);
    } finally {
      await root.delete(recursive: true);
    }
  });

  test('display name survives restart without changing the original pending intent', () async {
    final parent = await Directory('build/test-outbox').create(recursive: true);
    final root = await parent.createTemp('names-');
    try {
      final legacy = <String, dynamic>{
        'id': 'legacy',
        'route': 'queue_prepare',
        'payload': {'material_id': 'course'},
        'created_at': 1,
      };
      final old = PendingWrite.fromJson(legacy);
      expect(old.displayName, isNull);
      expect(old.toJson().containsKey('display_name'), isFalse);
      final outbox = RequestOutbox(root, newId: () => 'original');
      final original = await outbox.begin(
        'queue_prepare',
        {'material_id': 'course'},
        receiptKind: WriteReceiptKind.queueAdmission,
        displayName: '原视频 中文.mp4',
      );
      final bytes = await File('${root.path}/original.json').readAsBytes();
      final restarted = RequestOutbox(root, newId: () => 'must-not-be-created');
      final retry = await restarted.begin(
        original.route,
        Map.of(original.payload),
        receiptKind: original.receiptKind,
        displayName: '后来编辑的名字',
      );
      expect(retry.id, original.id);
      expect(retry.displayName, '原视频 中文.mp4');
      expect(retry.payload, {'material_id': 'course'});
      expect(await File('${root.path}/original.json').readAsBytes(), bytes);
      expect(await restarted.pending(), hasLength(1));
    } finally {
      await root.delete(recursive: true);
    }
  });

  test(
    'restart and retry preserve flushed UUID, timestamp and complete input',
    () async {
      final parent = await Directory('build/test-outbox')
          .create(recursive: true);
      final root = await parent.createTemp('restart-');
      try {
        final first = RequestOutbox(
          root,
          newId: () => '0199eb00-0000-7000-8000-000000000001',
        );
        final write = await first.begin('dictation', {
          'material_id': 'course',
          'sentence_id': 'sentence',
          'input': '中文 e\u0301',
        });
        // Simulate a request whose response never arrived, then a new process.
        final bytesBeforeSend = await File('${root.path}/${write.id}.json')
            .readAsBytes();
        expect(
          (jsonDecode(utf8.decode(bytesBeforeSend)) as Map)['payload'],
          write.payload,
        );
        final restarted = RequestOutbox(
          root,
          newId: () => '0199eb00-0000-7000-8000-000000000002',
        );
        final retry = await restarted.begin('dictation', Map.of(write.payload));
        expect(retry.id, write.id);
        expect(retry.createdAt, write.createdAt);
        expect(retry.payload, write.payload);
        expect(
          await File('${root.path}/${write.id}.json').readAsBytes(),
          bytesBeforeSend,
        );
        final edited = await restarted.begin('dictation', {
          ...write.payload,
          'input': 'a different submission',
        });
        expect(edited.id, isNot(write.id));
        expect(await restarted.pending(), hasLength(2));
        await restarted.finish(retry);
        expect((await restarted.pending()).single.id, edited.id);
      } finally {
        if (root.parent.absolute.path != parent.absolute.path) {
          throw StateError('Invalid test cleanup path');
        }
        await root.delete(recursive: true);
      }
    },
  );
}
