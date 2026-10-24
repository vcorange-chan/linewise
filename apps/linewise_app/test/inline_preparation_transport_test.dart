import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/queue_transport.dart';

void main() {
  for (final native in [false, true]) {
    for (final target in <String?>[null, 'zh', 'en']) {
      test(
        '${native ? "native" : "desktop"} audio ${target ?? "legacy"} request preserves preparation exactly',
        () async {
          final preparation = {
            'target_language': target,
            'translation_recipe': 'neighbor_context_v1',
          };
          final config = native
              ? {'model_path': 'model.bin', 'job_root': 'jobs'}
              : {'runtime': 'whisper_cpp_v1'};
          final original = PendingWrite('original-request', 'queue_audio', {
            'source_path': 'original.mp4',
            'language': 'en',
            if (target != null) 'preparation': preparation,
            native ? 'native_config' : 'whisper_config': config,
          }, 123);
          final persisted = PendingWrite.fromJson(
            Map<String, dynamic>.from(
              jsonDecode(jsonEncode(original.toJson())) as Map,
            ),
          );
          final result = await processingCommand(persisted);
          final body =
              result[native ? 'native_audio_source' : 'audio_source'] as Map;
          expect(body['config'], config);
          final request = body['request'] as Map;
          expect(request['idempotency_key'], 'original-request');
          expect(request['source_path'], 'original.mp4');
          expect(request['language'], 'en');
          if (target == null) {
            expect(request, {
              'idempotency_key': 'original-request',
              'source_path': 'original.mp4',
              'language': 'en',
            });
          } else {
            expect(request['preparation'], preparation);
          }
        },
      );
    }
  }
}
