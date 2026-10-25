import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/controller.dart';
import 'package:linewise_app/src/workspace/outbox.dart';
import 'package:linewise_app/src/workspace/platform.dart';
import 'package:linewise_app/src/workspace/queue_transport.dart';

class _UnusedWorkspaceApi implements WorkspaceApi {
  @override
  Future<void> open(String databasePath) async => throw UnimplementedError();
  @override
  Future<dynamic> query(Map<String, dynamic> command) async =>
      throw UnimplementedError();
  @override
  Future<dynamic> write(PendingWrite request) async =>
      throw UnimplementedError();
  @override
  Future<void> configure(
    Map<String, dynamic> config,
    Map<String, String> secrets,
  ) async => throw UnimplementedError();
}

const _id = '019abcde-1234-7123-8123-0123456789ab';

void main() {
  late WorkspaceController controller;
  setUp(() {
    final root = Directory('/private/client');
    controller = WorkspaceController(
      api: _UnusedWorkspaceApi(),
      root: root,
      outbox: RequestOutbox(Directory('${root.path}/outbox'), newId: () => _id),
      queueProcessing: true,
    );
    controller.preferences = {
      'local_whisper_model_path': '/private/imported/ggml-base.bin',
      'local_alignment_model_path': '/private/imported/english.onnx',
    };
  });
  tearDown(() => controller.dispose());

  test(
    'Android native queue freezes the imported CTC config before submission',
    () async {
      final original = PendingWrite(
        _id,
        'queue_audio',
        {
          'source_path': '/private/lesson.mp4',
          'language': 'en',
          'sentence_policy': 'sentence_first_v1',
          'native_config': controller.nativeAudioConfiguration,
        },
        123,
        receiptKind: WriteReceiptKind.queueAdmission,
      );
      final restored = PendingWrite.fromJson(
        Map<String, dynamic>.from(
          jsonDecode(jsonEncode(original.toJson())) as Map,
        ),
      );
      controller.preferences['local_alignment_model_path'] =
          '/private/new-model.onnx';
      final calls = <String>[];
      Map<String, dynamic>? submitted;
      final api = NativeWorkspaceApi(
        platformIsAndroid: true,
        prepareNativeRuntime: () async => calls.add('foreground-ready'),
        readCommand: (command) async {
          calls.add(command.keys.single);
          if (command.containsKey('queue_get')) return null;
          submitted = command;
          return {'request_id': _id};
        },
      );
      await api.write(restored);
      expect(calls, ['queue_get', 'foreground-ready', 'queue_submit']);
      final body =
          submitted!['queue_submit']['command']['native_audio_source'] as Map;
      expect(body['config'], {
        'model_path': '/private/imported/ggml-base.bin',
        'job_root': '${controller.root.path}/speech',
        'offline_alignment': {
          'model_path': '/private/imported/english.onnx',
          'job_root': '${controller.root.path}/offline-alignment',
        },
      });
      expect(body['request']['idempotency_key'], _id);
      expect(body['request']['sentence_policy'], 'sentence_first_v1');
      expect(body['request']['source_path'], '/private/lesson.mp4');
      expect(submitted!['queue_submit']['now_ms'], 123);
    },
  );

  test(
    'Android without an imported CTC model retains the exact old native wire',
    () async {
      controller.preferences['local_alignment_model_path'] = '';
      final config = controller.nativeAudioConfiguration;
      expect(config.containsKey('offline_alignment'), isFalse);
      final command = await processingCommand(
        PendingWrite(_id, 'queue_audio', {
          'source_path': '/private/lesson.mp4',
          'language': 'en',
          'native_config': config,
        }, 123),
      );
      final legacy = {
        'native_audio_source': {
          'request': {
            'idempotency_key': _id,
            'source_path': '/private/lesson.mp4',
            'language': 'en',
          },
          'config': {
            'model_path': '/private/imported/ggml-base.bin',
            'job_root': '${controller.root.path}/speech',
          },
        },
      };
      expect(jsonEncode(command), jsonEncode(legacy));
    },
  );

  test(
    'existing Windows audio configuration is forwarded byte-for-byte',
    () async {
      final windows = {
        'runtime': 'whisper_cpp_cuda_v1',
        'executable': '/private/linewise-whisper-worker.exe',
        'ffmpeg': '/private/ffmpeg.exe',
        'model_dir': '/private/models',
        'model': 'ggml-base.bin',
        'job_root': '/private/speech',
        'offline_alignment': {
          'model_path': '/private/models/english.onnx',
          'job_root': '/private/offline-alignment',
        },
      };
      final before = jsonEncode(windows);
      final command = await processingCommand(
        PendingWrite(_id, 'queue_audio', {
          'source_path': '/private/windows.mp4',
          'language': 'en',
          'whisper_config': windows,
        }, 123),
      );
      expect(command.keys.single, 'audio_source');
      expect(jsonEncode(command['audio_source']['config']), before);
      expect(jsonEncode(windows), before);
    },
  );
}
