import 'dart:async';
import 'dart:io';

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
const textIntent = PendingWrite(
  id,
  'queue_import',
  {
    'source_path': '/private/source.txt',
    'audio_path': '/private/source.mp4',
    'format': 'txt',
    'language': 'en',
    'native_alignment_config': {
      'model_path': '/private/alignment.onnx',
      'job_root': '/private/alignment',
    },
    'alignment_config': null,
  },
  123,
  receiptKind: WriteReceiptKind.queueAdmission,
);

void main() {
  test('paired subtitle media starts native runtime once after ACK lookup and replays without reading files', () async {
    final parent = await Directory('build/test-android-subtitle-media')
        .create(recursive: true);
    final directory = await parent.createTemp('case-');
    final source = await File('${directory.path}/lesson.vtt')
        .writeAsString('WEBVTT\n\n00:00.000 --> 00:01.000\nHello.');
    final calls = <String>[];
    Map<String, dynamic>? sent;
    var admitted = false;
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async => calls.add('foreground-ready'),
      readCommand: (command) async {
        calls.add(command.keys.single);
        if (command.containsKey('queue_get')) {
          return admitted ? {'request_id': id} : null;
        }
        sent = command;
        admitted = true;
        return {'request_id': id};
      },
    );
    final config = {
      'source_path': '${directory.path}/lesson.wav',
      'job_root': '${directory.path}/media',
      'decode': null,
    };
    final request = PendingWrite(
      id,
      'queue_import',
      {
        'source_path': source.path,
        'format': 'vtt',
        'language': 'en',
        'audio_path': config['source_path'],
        'subtitle_media_config': config,
        'native_subtitle_media': true,
      },
      123,
      receiptKind: WriteReceiptKind.queueAdmission,
    );
    try {
      await api.write(request);
      expect(calls, ['queue_get', 'foreground-ready', 'queue_submit']);
      final body =
          sent!['queue_submit']['command']['native_subtitle_media'] as Map;
      expect(body['config'], config);
      expect(body['request']['idempotency_key'], id);
      expect(body['request']['source'], await source.readAsBytes());
      expect(body['request']['format'], 'vtt');
      await source.delete();
      calls.clear();
      final replayed = await api.write(request) as Map;
      expect(replayed['request_id'], id);
      expect(calls, ['queue_get']);
    } finally {
      if (await source.exists()) await source.delete();
      await directory.delete();
    }
  });

  test('native TXT admission starts the service and sends its original request once', () async {
    final calls = <String>[];
    Map<String, dynamic>? sent;
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async => calls.add('foreground-ready'),
      readCommand: (command) async {
        calls.add(command.keys.single);
        if (command.containsKey('queue_get')) return null;
        sent = command;
        return {'request_id': id};
      },
    );
    await api.write(textIntent);
    expect(calls, ['queue_get', 'foreground-ready', 'queue_submit']);
    expect(sent, {
      'queue_submit': {
        'command': {
          'native_text_file': {
            'request': {
              'idempotency_key': id,
              'source_path': '/private/source.txt',
              'language': 'en',
              'audio_path': '/private/source.mp4',
            },
            'config': {
              'model_path': '/private/alignment.onnx',
              'job_root': '/private/alignment',
            },
          },
        },
        'now_ms': 123,
      },
    });
  });

  test('TXT resume follows the shared native-runtime projection', () async {
    for (final needsRuntime in [false, true]) {
      final calls = <String>[];
      final resume = {
        'queue_resume': {'request_id': id, 'expected_revision': 7},
      };
      final api = NativeWorkspaceApi(
        platformIsAndroid: true,
        prepareNativeRuntime: () async => calls.add('foreground-ready'),
        readCommand: (command) async {
          calls.add(command.keys.single);
          if (command.containsKey('queue_get')) {
            return {
              'operation': 'text_file',
              'requires_native_runtime': needsRuntime,
              'allowed_actions': ['resume'],
            };
          }
          expect(command, resume);
          return {'request_id': id};
        },
      );
      await api.query(resume);
      expect(calls, [
        'queue_get',
        if (needsRuntime) 'foreground-ready',
        'queue_resume',
      ]);
    }
  });
  test('idle cleanup never hides completed work and never stops active or unknown state', () async {
    var state = 'active';
    var stops = 0;
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async {},
      stopNativeRuntime: () async {
        stops++;
        if (stops == 1) throw StateError('service reply unavailable');
        return stops > 2;
      },
      readCommand: (command) async {
        if (command.containsKey('queue_get')) return null;
        if (command.containsKey('queue_submit')) return {'request_id': id};
        return {
          'queue_depth': 0,
          'jobs': [
            {'state': state},
          ],
        };
      },
    );
    await api.write(intent);
    for (final active in [
      'active',
      'cancelling',
      'restoring',
      'future_state',
    ]) {
      state = active;
      await api.query({'queue_snapshot': <String, dynamic>{}});
      expect(stops, 0);
    }
    state = 'completed';
    for (var i = 0; i < 4; i++) {
      final result =
          await api.query({'queue_snapshot': <String, dynamic>{}}) as Map;
      expect((result['jobs'] as List).single['state'], 'completed');
    }
    expect(
      stops,
      3,
    ); // throw, false, actual stop; later idle reads do not repeat.
  });

  test('an old idle queue response cannot stop a newer admission', () async {
    final delayed = Completer<Map<String, dynamic>>();
    var starts = 0;
    var stops = 0;
    final api = NativeWorkspaceApi(
      platformIsAndroid: true,
      prepareNativeRuntime: () async {
        starts++;
      },
      stopNativeRuntime: () async {
        stops++;
        return true;
      },
      readCommand: (command) async {
        if (command.containsKey('queue_get')) return null;
        if (command.containsKey('queue_snapshot')) return delayed.future;
        return {
          'request_id':
              command['queue_submit']['command']['native_audio_source']['request']['idempotency_key'],
        };
      },
    );
    await api.write(intent);
    final stale = api.query({'queue_snapshot': <String, dynamic>{}});
    await api.write(
      PendingWrite(
        '019abcde-1234-7123-8123-0123456789ac',
        intent.route,
        intent.payload,
        intent.createdAt,
        receiptKind: intent.receiptKind,
      ),
    );
    delayed.complete({'queue_depth': 0, 'jobs': <dynamic>[]});
    await stale;
    expect(starts, 2); // Existing cleanup ownership is not cached OS admission.
    expect(stops, 0);
  });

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
      for (final original in [intent, textIntent]) {
        calls.clear();
        final receipt = await api.write(original) as Map;
        expect(receipt['request_id'], id);
        expect(calls, ['queue_get']);
      }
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
