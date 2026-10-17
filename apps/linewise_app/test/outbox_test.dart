import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';

void main() {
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
