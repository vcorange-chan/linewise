import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/queue_transport.dart';

void main() {
  test('sentence policy passes both audio transports and never upgrades old intent', () async {
    for (final native in [false, true]) {
      final payload = <String, dynamic>{
        'source_path': '/private/lesson.mp4',
        'language': 'zh',
        'sentence_policy': 'sentence_first_v1',
        if (native)
          'native_config': {'model_path': '', 'job_root': '/private/jobs'}
        else
          'whisper_config': {
            'runtime': 'whisper_cpp_v1',
            'job_root': '/private/jobs',
          },
      };
      final request = PendingWrite(
        '019a0000-0000-7000-8000-000000009801',
        'queue_audio',
        payload,
        123,
      );
      final key = native ? 'native_audio_source' : 'audio_source';
      final command = await processingCommand(request);
      expect(command[key]['request']['sentence_policy'], 'sentence_first_v1');
      expect(
        (command[key]['config'] as Map).containsKey('sentence_policy'),
        isFalse,
      );
      final old = PendingWrite(
        request.id,
        request.route,
        {...payload}..remove('sentence_policy'),
        request.createdAt,
      );
      final legacy = await processingCommand(old);
      expect(
        (legacy[key]['request'] as Map).containsKey('sentence_policy'),
        isFalse,
      );
      expect(old.payload.containsKey('sentence_policy'), isFalse);
    }
  });
}
