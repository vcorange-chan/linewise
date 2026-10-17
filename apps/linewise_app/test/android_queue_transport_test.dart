import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';

const id = '019abcde-1234-7123-8123-0123456789ab';
const intent = PendingWrite(
  id,
  'queue_audio',
  {
    'source_path': '/private/source.mp4',
    'language': 'en',
    'native_config': {
      'model_path': '/private/model.bin',
      'job_root': '/private/speech',
    },
  },
  123,
  receiptKind: WriteReceiptKind.queueAdmission,
);

void main() {
  test('Android source admission starts FGS only after original ACK lookup, with one native command', () async {
    final sequence = <String>[];
    final commands = <Map<String, dynamic>>[];
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async {
        sequence.add('foreground-ready');
      },
      readCommand: (command) async {
        sequence.add(command.keys.single);
        commands.add(command);
        return command.containsKey('queue_get') ? null : {'request_id': id};
      },
    );
    await api.write(intent);
    expect(sequence, ['queue_get', 'foreground-ready', 'queue_submit']);
    expect(commands.last, {
      'queue_submit': {
        'command': {
          'native_audio_source': {
            'request': {
              'idempotency_key': id,
              'source_path': '/private/source.mp4',
              'language': 'en',
            },
            'config': {
              'model_path': '/private/model.bin',
              'job_root': '/private/speech',
            },
          },
        },
        'now_ms': 123,
      },
    });
  });

  test(
    'existing admission replays without native setup, files or another submit',
    () async {
      final calls = <String>[];
      final api = NativeWorkspaceApi(
        platformIsAndroid: true,
        prepareNativeRuntime: () async {
          fail('Existing receipt must not start service');
        },
        readCommand: (command) async {
          calls.add(command.keys.single);
          return {'request_id': id, 'state': 'completed'};
        },
      );
      final receipt = await api.write(intent) as Map;
      expect(receipt['request_id'], id);
      expect(calls, ['queue_get']);
    },
  );

  test(
    'foreground refusal retains the original intent and prevents dispatch',
    () async {
      final calls = <String>[];
      final api = NativeWorkspaceApi(
        platformIsAndroid: true,
        prepareNativeRuntime: () async {
          throw StateError('background');
        },
        readCommand: (command) async {
          calls.add(command.keys.single);
          return null;
        },
      );
      await expectLater(api.write(intent), throwsStateError);
      expect(calls, ['queue_get']);
      expect(intent.id, id);
      expect(intent.receiptKind, WriteReceiptKind.queueAdmission);
    },
  );

  test('resume obtains foreground admission and forwards the original Rust CAS unchanged', () async {
    final calls = <String>[];
    final resume = {
      'queue_resume': {'request_id': id, 'expected_revision': 7},
    };
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async {
        calls.add('foreground-ready');
      },
      readCommand: (command) async {
        calls.add(command.keys.single);
        if (command.containsKey('queue_get')) {
          return {
            'operation': 'audio_source',
            'allowed_actions': ['resume'],
          };
        }
        expect(command, resume);
        return {'request_id': id};
      },
    );
    await api.query(resume);
    expect(calls, ['queue_get', 'foreground-ready', 'queue_resume']);
  });

  test(
    'plain reads and Rust-denied resume never start a native service',
    () async {
      final api = NativeWorkspaceApi(
        platformIsAndroid: true,
        prepareNativeRuntime: () async {
          fail('No native execution is requested');
        },
        readCommand: (command) async => {
          'operation': 'audio_source',
          'allowed_actions': <String>[],
        },
      );
      await api.query({'queue_snapshot': <String, dynamic>{}});
      await api.query({
        'queue_get': {'request_id': id},
      });
      await api.query({
        'queue_resume': {'request_id': id, 'expected_revision': 7},
      });
    },
  );
}
