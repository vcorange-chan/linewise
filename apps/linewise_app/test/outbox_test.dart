import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

void main() {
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
